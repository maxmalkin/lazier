use std::cell::{Cell, RefCell};

pub const SEEN_SECS: u64 = 60;
pub const STUCK_SECS: u64 = 15 * 60;
pub const SPARK_CELLS: usize = 10;
const GLYPHS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

pub fn age_label(age: u64) -> String {
    match age {
        0..=4 => "now".to_string(),
        5..=59 => format!("{age}s"),
        60..=3599 => format!("{}m", age / 60),
        3600..=86399 => format!("{}h", age / 3600),
        _ => format!("{}d", age / 86400),
    }
}

pub fn label_ttl(age: u64) -> u64 {
    match age {
        0..=4 => 5 - age,
        5..=59 => 1,
        60..=3599 => 60 - age % 60,
        3600..=86399 => 3600 - age % 3600,
        _ => 86400 - age % 86400,
    }
}

pub fn age_of(t: u64, now: u64) -> String {
    if t == 0 { "-".to_string() } else { age_label(now.saturating_sub(t)) }
}

pub fn spark_levels(ticks: impl Iterator<Item = u64>, now: u64) -> [u8; SPARK_CELLS] {
    let mut counts = [0u32; SPARK_CELLS];
    let this = now / 60;
    for t in ticks {
        let back = this.saturating_sub(t / 60) as usize;
        if back < SPARK_CELLS && t <= now + 60 {
            counts[SPARK_CELLS - 1 - back] += 1;
        }
    }
    let max = counts.iter().copied().max().unwrap_or(0);
    counts.map(|c| if c == 0 { 0 } else { (c * 7).div_ceil(max) as u8 })
}

pub fn spark_text(levels: &[u8; SPARK_CELLS]) -> String {
    levels.iter().map(|l| GLYPHS[(*l as usize).min(7)]).collect()
}

#[derive(Default, Debug)]
pub struct Marks {
    stamps: RefCell<Vec<u64>>,
    edges: RefCell<Vec<u64>>,
    spark: Cell<bool>,
}

impl Marks {
    pub fn age(&self, t: u64) {
        if t > 0 {
            self.stamps.borrow_mut().push(t);
        }
    }

    pub fn edge(&self, at: u64) {
        self.edges.borrow_mut().push(at);
    }

    pub fn spark(&self) {
        self.spark.set(true);
    }

    pub fn next(&self, now: u64) -> Option<u64> {
        let stamps = self.stamps.borrow();
        let edges = self.edges.borrow();
        let ages = stamps.iter().map(|t| label_ttl(now.saturating_sub(*t)));
        let edges = edges.iter().filter(|e| **e > now).map(|e| e - now);
        let spark = self.spark.get().then(|| 60 - now % 60);
        ages.chain(edges).chain(spark).min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn age_labels_step_through_the_units() {
        let cases = [
            (0, "now"),
            (4, "now"),
            (5, "5s"),
            (12, "12s"),
            (59, "59s"),
            (60, "1m"),
            (240, "4m"),
            (3599, "59m"),
            (3600, "1h"),
            (3 * 3600 + 5, "3h"),
            (86400, "1d"),
            (2 * 86400 + 9, "2d"),
        ];
        for (age, text) in cases {
            assert_eq!(age_label(age), text, "{age}");
        }
        assert_eq!(age_of(0, 99), "-");
        assert_eq!(age_of(90, 100), "10s");
        assert_eq!(age_of(200, 100), "now");
    }

    #[test]
    fn a_label_lives_until_the_next_step() {
        assert_eq!(label_ttl(0), 5);
        assert_eq!(label_ttl(4), 1);
        assert_eq!(label_ttl(5), 1);
        assert_eq!(label_ttl(59), 1);
        assert_eq!(label_ttl(60), 60);
        assert_eq!(label_ttl(61), 59);
        assert_eq!(label_ttl(3599), 1);
        assert_eq!(label_ttl(3600), 3600);
        assert_eq!(label_ttl(86400 + 10), 86390);
        for age in 0..400u64 {
            let ttl = label_ttl(age);
            assert!(ttl >= 1);
            assert_ne!(age_label(age), age_label(age + ttl), "{age}");
            assert_eq!(age_label(age), age_label(age + ttl - 1), "{age}");
        }
    }

    #[test]
    fn sparkline_counts_events_per_minute() {
        let now = 6000;
        let ticks = [6000, 5990, 5940, 5400, 5399, 100];
        let levels = spark_levels(ticks.into_iter(), now);
        assert_eq!(levels[9], 4);
        assert_eq!(levels[8], 7);
        assert_eq!(levels.iter().filter(|l| **l > 0).count(), 2);
        assert_eq!(spark_text(&[0; SPARK_CELLS]), "▁▁▁▁▁▁▁▁▁▁");
        assert_eq!(spark_text(&levels).chars().nth(8), Some('█'));
    }

    #[test]
    fn a_full_cell_is_the_tallest() {
        let levels = spark_levels([60u64, 61].into_iter(), 70);
        assert_eq!(levels[9], 7);
        assert_eq!(spark_text(&levels).chars().last(), Some('█'));
        let low = spark_levels([60u64, 5, 5, 5, 5, 5, 5, 5].into_iter(), 70);
        assert_eq!(low[9], 1);
    }

    #[test]
    fn the_deadline_is_the_nearest_visible_change() {
        let m = Marks::default();
        assert_eq!(m.next(1000), None);
        m.age(0);
        assert_eq!(m.next(1000), None);
        m.age(1000 - 100);
        assert_eq!(m.next(1000), Some(20));
        m.age(1000 - 12);
        assert_eq!(m.next(1000), Some(1));
        let m = Marks::default();
        m.age(10_000 - 3600 * 2 - 5);
        assert_eq!(m.next(10_000), Some(3595));
        m.edge(10_007);
        assert_eq!(m.next(10_000), Some(7));
        m.edge(9_999);
        assert_eq!(m.next(10_000), Some(7));
        m.spark();
        assert_eq!(m.next(10_000), Some(7));
        let m = Marks::default();
        m.spark();
        assert_eq!(m.next(1000), Some(20));
        assert_eq!(m.next(1020), Some(60));
    }

    #[test]
    fn nothing_visible_means_no_timer() {
        assert_eq!(Marks::default().next(5), None);
    }
}
