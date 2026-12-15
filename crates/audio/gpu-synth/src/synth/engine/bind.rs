use super::*;

use crate::gpu::{CHUNK_PARAMS_MIX_BINDING, CHUNK_PARAMS_RENDER_BINDING, ChunkParams};

impl GpuSynth {
    pub(crate) fn update_mix_params(&mut self, base: u64) -> Result<(), SynthError> {
        let block = self.config.block_size as u32;
        let end = base + block as u64;
        let sr = self.config.sample_rate;

        let in_block = self.take_block_mix_events(end);
        let events = self.build_mix_events(&in_block, base);
        let mut starts = self.advance_channel_starts(&in_block, end, sr);
        self.upload_mix_event_buf(&events)?;
        let params = self.build_mix_params(&mut starts, events.len() as u32, block, sr)?;
        self.debug_dump_mix_state(base);
        // 这里的 `queue` 在 scratch 取用之后再借用：`mem::take` 需要独占
        // `self`，提前持有的队列借用无法跨越。
        let queue = &self.res.ctx.queue;
        queue.write_buffer(&self.mix_params_buf, 0, bytemuck::cast_slice(&[params]));
        self.upload_mix_bucket_tables()?;
        // scratch 归还（下块复用，零分配）
        self.mix_events = events;
        self.mix_starts = starts;
        Ok(())
    }

    /// 取出本块到期的控制器事件，按 `(channel, frame)` 排好序交给调用方。
    fn take_block_mix_events(&mut self, end: u64) -> Vec<(u64, u8, u8, u8)> {
        // Take this block's deferred controller events; keep the rest for
        // the blocks that follow. PREF-006 B：两个缓冲均复用——`pending_mix_events`
        // 原地 retain 保留后续事件，`mix_in_block` 为常驻 scratch。
        let mut pending = std::mem::take(&mut self.pending_mix_events);
        let mut in_block = std::mem::take(&mut self.mix_in_block);
        in_block.clear();
        pending.retain(|ev| {
            if ev.0 < end {
                in_block.push(*ev);
                false
            } else {
                true
            }
        });
        self.pending_mix_events = pending;
        // REF-LGS-004：按 (channel, frame) 排序——同一通道内仍是帧升序（稳定排序
        // 保留同帧事件的原始先后），mix 内核因此可以二分定位本通道的事件段，
        // 只扫描自己的事件；缓存局部性也从「全块事件」缩到「本通道事件」。
        // 键打包成 u64：块内帧 < 8192，高 32 位放 channel，比较比元组便宜。
        in_block.sort_by_key(|e| (u64::from(e.1) << 32) | (e.0 & 0xFFFF_FFFF));
        in_block
    }

    /// 把块内事件元组转成 mix 内核的 `MixEvent`（帧号取块内相对值）。
    fn build_mix_events(&mut self, in_block: &[(u64, u8, u8, u8)], base: u64) -> Vec<MixEvent> {
        // Frame-exact controller curve: the mix kernel replays this block's
        // events against the block-start lerp states, so the output does not
        // depend on the block size or on how many events a block contains.
        let mut events = std::mem::take(&mut self.mix_events);
        events.clear();
        events.extend(in_block.iter().map(|e| MixEvent {
            frame: (e.0 - base) as u32,
            channel: e.1 as u32,
            cc: e.2 as u32,
            value: e.3 as f32 / 128.0,
        }));
        events
    }

    /// 采集块起点的 lerp 状态，并把 CPU 侧状态机推进到块末。
    fn advance_channel_starts(
        &mut self,
        in_block: &[(u64, u8, u8, u8)],
        end: u64,
        sr: u32,
    ) -> Vec<MixStart> {
        // Per-channel block-start states, then advance the CPU-side lerp
        // state machines through this block (all events + the block end) so
        // the next block starts from the right values.
        let mut starts = std::mem::take(&mut self.mix_starts);
        starts.clear();
        // 事件已按 channel 聚集：一次线性扫描代替「每通道 filter 全表」
        // （16 通道 × 2048 事件 → 1 × 2048）。
        let mut ev_idx = 0usize;
        for ch_idx in 0..self.channels.len() {
            let st = &mut self.channels[ch_idx];
            starts.push(MixStart {
                vol: st.volume.current,
                vol_step: st.volume.step,
                vol_end: st.volume.end,
                expr: st.expression.current,
                expr_step: st.expression.step,
                expr_end: st.expression.end,
                pan: st.pan.current,
                pan_step: st.pan.step,
                pan_end: st.pan.end,
                _pad: [0.0; 3],
            });
            while let Some(ev) = in_block.get(ev_idx) {
                if ev.1 as usize != ch_idx {
                    break;
                }
                let (s, cc, value) = (ev.0, ev.2, ev.3);
                match cc {
                    0x07 => {
                        st.volume.advance_to(s);
                        st.volume.set_end(value as f32 / 128.0, sr);
                    }
                    0x0B => {
                        st.expression.advance_to(s);
                        st.expression.set_end(value as f32 / 128.0, sr);
                    }
                    0x0A | 0x08 => {
                        st.pan.advance_to(s);
                        st.pan.set_end(value as f32 / 128.0, sr);
                    }
                    _ => {}
                }
                ev_idx += 1;
            }
            st.volume.advance_to(end);
            st.expression.advance_to(end);
            st.pan.advance_to(end);
        }
        starts
    }

    /// 上传本块的 `MixEvent` 表；缓冲增长时标记 bind group 需要重建。
    fn upload_mix_event_buf(&mut self, events: &[MixEvent]) -> Result<(), SynthError> {
        let device = &self.res.ctx.device;
        let queue = &self.res.ctx.queue;
        if self
            .mix_events_buf
            .write(device, queue, 0, bytemuck::cast_slice(events))?
        {
            self.mix_bg_dirty = true;
        }
        Ok(())
    }

    /// 组装本块的 `MixParams`：通道起始状态补齐到定长 `MAX_MIDI_CHANNELS`。
    fn build_mix_params(
        &self,
        starts: &mut Vec<MixStart>,
        event_count: u32,
        block: u32,
        sr: u32,
    ) -> Result<MixParams, SynthError> {
        // `starts` 是定长数组（上限 256）：未使用的通道槽位保持零值。
        starts.resize(MAX_MIDI_CHANNELS, bytemuck::Zeroable::zeroed());
        let starts_arr: [MixStart; MAX_MIDI_CHANNELS] = starts
            .as_slice()
            .try_into()
            .map_err(|_| SynthError::Gpu("channel count mismatch".into()))?;
        Ok(MixParams {
            voice_count: self.active_voice_count,
            block_size: block,
            channel_count: self.channels.len() as u32,
            event_count,
            lerp_len: sr as f32 * 0.01,
            _pad: [0.0; 3],
            starts: starts_arr,
        })
    }

    /// `LUMINO_VOICEDUMP` 调试输出：只在固定帧窗口打印通道 0 的三个控制器值。
    fn debug_dump_mix_state(&self, base: u64) {
        // PREF-006 B：环境开关一次性缓存（每块 `env::var` 会走进程锁）
        static VOICEDUMP: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *VOICEDUMP.get_or_init(|| std::env::var("LUMINO_VOICEDUMP").is_ok())
            && base > 415_000
            && base < 420_000
        {
            let s = &self.channels[0];
            eprintln!(
                "[mix] base={base} ch0 vol={:.4} expr={:.4} pan={:.4}",
                s.volume.current, s.expression.current, s.pan.current
            );
        }
    }

    /// 上传 mix 桶表（偏移 + 声部索引）；缓冲增长时标记 bind group 需要重建。
    fn upload_mix_bucket_tables(&mut self) -> Result<(), SynthError> {
        // REF-LGS-001: upload the stable buckets (offsets + indices) used by
        // the per-channel gather. **Offsets are uploaded even when
        // `active_voice_count == 0`**: a block whose voices ended on the GPU
        // still takes the normal dispatch path (the CPU list is pruned during
        // `upload_voices`), and reusing the previous block's buckets would
        // re-sum its stale `voice_out` into the output (observed as a one-
        // block replay after a voice ends).
        let device = &self.res.ctx.device;
        let queue = &self.res.ctx.queue;
        let mut grown = false;
        if !self.mix_bucket_offsets.is_empty() {
            grown |= self.mix_buckets_buf.write(
                device,
                queue,
                0,
                bytemuck::cast_slice(&self.mix_bucket_offsets),
            )?;
        }
        if !self.mix_bucket_indices.is_empty() {
            grown |= self.mix_buckets_buf.write(
                device,
                queue,
                (MIX_BUCKET_OFFSETS * 4) as u64,
                bytemuck::cast_slice(&self.mix_bucket_indices),
            )?;
        }
        if grown {
            self.mix_bg_dirty = true;
        }
        Ok(())
    }

    pub(crate) fn rebuild_bind_groups(&mut self) {
        let device = &self.res.ctx.device;
        let mut entries: Vec<wgpu::BindGroupEntry> = Vec::with_capacity(14);
        entries.push(wgpu::BindGroupEntry {
            binding: 0,
            resource: self.buffers.params_dyn_buf.buffer().as_entire_binding(),
        });
        for (i, chunk) in self.samples_chunks.iter().enumerate() {
            entries.push(wgpu::BindGroupEntry {
                binding: SAMPLES_CHUNK_BINDING_BASE + i as u32,
                resource: chunk.buffer().as_entire_binding(),
            });
        }
        entries.extend([
            wgpu::BindGroupEntry {
                binding: crate::gpu::SINC_BINDING,
                resource: self.buffers.sinc_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: crate::gpu::ENV_BINDING,
                resource: self.buffers.env_buf.buffer().as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: crate::gpu::STATES_BINDING,
                resource: self.buffers.states_buf.buffer().as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: crate::gpu::VOICE_OUT_BINDING,
                resource: self.buffers.voice_out_buf.buffer().as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: CHUNK_PARAMS_RENDER_BINDING,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &self.chunk_params_buf,
                    offset: 0,
                    size: wgpu::BufferSize::new(ChunkParams::SIZE as u64),
                }),
            },
            wgpu::BindGroupEntry {
                binding: crate::gpu::PARAMS_STATIC_BINDING,
                resource: self.buffers.params_static_buf.buffer().as_entire_binding(),
            },
        ]);
        self.render_bg = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("render bind group"),
            layout: &self.res.render_layout,
            entries: &entries,
        }));
        self.mix_bg = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("mix bind group"),
            layout: &self.res.mix_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.buffers.voice_out_buf.buffer().as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.out_storage_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.mix_buckets_buf.buffer().as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: self.mix_events_buf.buffer().as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: self.mix_params_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: self.mix_partial_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: CHUNK_PARAMS_MIX_BINDING,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &self.chunk_params_buf,
                        offset: 0,
                        size: wgpu::BufferSize::new(ChunkParams::SIZE as u64),
                    }),
                },
            ],
        }));
        self.render_bg_dirty = false;
        self.mix_bg_dirty = false;
    }

    pub(crate) fn rebuild_mix_bind_group(&mut self) {
        let device = &self.res.ctx.device;
        self.mix_bg = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("mix bind group"),
            layout: &self.res.mix_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.buffers.voice_out_buf.buffer().as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.out_storage_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.mix_buckets_buf.buffer().as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: self.mix_events_buf.buffer().as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: self.mix_params_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: self.mix_partial_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: CHUNK_PARAMS_MIX_BINDING,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &self.chunk_params_buf,
                        offset: 0,
                        size: wgpu::BufferSize::new(ChunkParams::SIZE as u64),
                    }),
                },
            ],
        }));
        self.mix_bg_dirty = false;
    }
}
