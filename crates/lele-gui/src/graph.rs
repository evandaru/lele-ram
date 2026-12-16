use gtk4::cairo::Context;
use std::collections::VecDeque;

#[derive(Debug, Clone, Copy)]
pub struct GraphPoint {
    pub used_pct: f64,
    pub avail_pct: f64,
    pub compr_pct: f64,
    pub swap_pct: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeRange {
    OneMin,
    FiveMin,
    FifteenMin,
    OneHour,
}

impl TimeRange {
    pub fn sample_limit(self) -> usize {
        // Assuming 2s sample interval
        match self {
            Self::OneMin => 30,
            Self::FiveMin => 150,
            Self::FifteenMin => 450,
            Self::OneHour => 1800,
        }
    }
}

pub struct GraphHistory {
    pub points: VecDeque<GraphPoint>,
    pub range: TimeRange,
    pub dark: bool,
}

impl GraphHistory {
    pub fn new(dark: bool) -> Self {
        Self {
            points: VecDeque::with_capacity(1800),
            range: TimeRange::FiveMin,
            dark,
        }
    }

    pub fn push(&mut self, pt: GraphPoint) {
        if self.points.len() >= 1800 {
            self.points.pop_front();
        }
        self.points.push_back(pt);
    }

    pub fn draw(&self, cr: &Context, w: i32, h: i32) {
        let width = w as f64;
        let height = h as f64;
        if width < 20.0 || height < 20.0 {
            return;
        }

        // Background
        if self.dark {
            cr.set_source_rgb(0.10, 0.11, 0.13);
        } else {
            cr.set_source_rgb(0.97, 0.98, 0.99);
        }
        let _ = cr.paint();

        // Subtle horizontal grid lines (25%, 50%, 75%)
        cr.set_line_width(1.0);
        for pct in [25.0, 50.0, 75.0] {
            let y = height - (pct / 100.0) * (height - 16.0) - 8.0;
            if self.dark {
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.07);
            } else {
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.08);
            }
            cr.move_to(0.0, y);
            cr.line_to(width, y);
            let _ = cr.stroke();
        }

        let limit = self.range.sample_limit();
        let start = self.points.len().saturating_sub(limit);
        let slice: Vec<&GraphPoint> = self.points.iter().skip(start).collect();
        if slice.len() < 2 {
            return;
        }

        let draw_series = |get_val: fn(&GraphPoint) -> f64, r: f64, g: f64, b: f64, fill: bool| {
            cr.set_line_width(2.0);
            cr.set_source_rgb(r, g, b);
            let n = slice.len();
            for (i, pt) in slice.iter().enumerate() {
                let x = (i as f64 / (n - 1).max(1) as f64) * width;
                let v = get_val(pt).clamp(0.0, 100.0);
                let y = height - (v / 100.0) * (height - 16.0) - 8.0;
                if i == 0 {
                    cr.move_to(x, y);
                } else {
                    cr.line_to(x, y);
                }
            }
            let _ = cr.stroke_preserve();
            if fill {
                cr.line_to(width, height);
                cr.line_to(0.0, height);
                cr.close_path();
                cr.set_source_rgba(r, g, b, 0.12);
                let _ = cr.fill();
            } else {
                cr.new_path();
            }
        };

        // RAM Usage (Blue, filled)
        draw_series(|p| p.used_pct, 0.04, 0.52, 1.0, true);
        // Available RAM (Green)
        draw_series(|p| p.avail_pct, 0.19, 0.82, 0.35, false);
        // Compressed ZRAM (Purple)
        draw_series(|p| p.compr_pct, 0.75, 0.35, 0.95, false);
        // Swap Usage (Orange)
        draw_series(|p| p.swap_pct, 1.0, 0.62, 0.04, false);
    }
}
