//! 基准统计：按操作名累计样本，输出中位/最小/最大耗时。

/// 单个操作行。
struct OpRow {
    name: &'static str,
    times_ms: Vec<f64>,
    detail: String,
}

/// 基准统计收集器。
pub struct BenchStats {
    rows: Vec<OpRow>,
}

impl BenchStats {
    /// 创建空统计。
    pub fn new() -> Self {
        Self { rows: Vec::new() }
    }

    /// 记录一次无明细样本。
    pub fn record(&mut self, name: &'static str, ms: f64) {
        self.record_detail(name, ms, String::new());
    }

    /// 记录一次带明细的样本（同名的最后一次非空明细生效）。
    pub fn record_detail(&mut self, name: &'static str, ms: f64, detail: impl Into<String>) {
        let detail = detail.into();
        if let Some(row) = self.rows.iter_mut().find(|row| row.name == name) {
            row.times_ms.push(ms);
            if !detail.is_empty() {
                row.detail = detail;
            }
            return;
        }
        self.rows.push(OpRow {
            name,
            times_ms: vec![ms],
            detail,
        });
    }

    /// 打印汇总表。
    pub fn report(&self) {
        println!();
        println!("── 链路耗时汇总（ms；多轮取中位）──");
        println!(
            "口径：提交=文档数据层；消费=下一帧 UI 线程（生产实例重建，不含渲染线程 GPU）；完整=提交+消费"
        );
        for row in &self.rows {
            if row.times_ms.is_empty() {
                continue;
            }
            let median = median(&row.times_ms);
            let min = row.times_ms.iter().copied().fold(f64::INFINITY, f64::min);
            let max = row.times_ms.iter().copied().fold(0.0f64, f64::max);
            if row.detail.is_empty() {
                println!(
                    "{:<36} | 中位 {:>9.2} | 最小 {:>9.2} | 最大 {:>9.2} | 样本 {}",
                    row.name,
                    median,
                    min,
                    max,
                    row.times_ms.len()
                );
            } else {
                println!(
                    "{:<36} | 中位 {:>9.2} | 最小 {:>9.2} | 最大 {:>9.2} | 样本 {} | {}",
                    row.name,
                    median,
                    min,
                    max,
                    row.times_ms.len(),
                    row.detail
                );
            }
        }
    }
}

impl Default for BenchStats {
    fn default() -> Self {
        Self::new()
    }
}

/// 中位数（空样本返回 0）。
fn median(xs: &[f64]) -> f64 {
    if xs.is_empty() {
        return 0.0;
    }
    let mut sorted = xs.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    sorted[sorted.len() / 2]
}
