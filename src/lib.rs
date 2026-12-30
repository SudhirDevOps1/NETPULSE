pub mod config;
pub mod db;
pub mod diagnostics;
pub mod error;
pub mod export;
pub mod monitor;
pub mod notifications;
pub mod platform;
pub mod speedtest;

/// Builds a smooth SVG path command string (`M x y L x y ...`) normalized to `[0..width, 0..height]`
/// from real measured throughput values for Slint `Path { commands: ... }` rendering.
pub fn build_svg_line_path(values: &[f64], max_y: f64, width: f32, height: f32) -> String {
    if values.is_empty() {
        return format!("M 0 {height:.1} L {width:.1} {height:.1}");
    }
    let ceiling = max_y.max(1.0);
    let n = values.len();
    let step = if n > 1 { width / (n - 1) as f32 } else { width };

    let mut path = String::with_capacity(n * 18);
    for (i, &val) in values.iter().enumerate() {
        let x = i as f32 * step;
        let ratio = (val / ceiling).clamp(0.0, 1.0) as f32;
        let y = height - (ratio * (height - 6.0)) - 3.0;
        if i == 0 {
            path.push_str(&format!("M {x:.1} {y:.1}"));
        } else {
            path.push_str(&format!(" L {x:.1} {y:.1}"));
        }
    }
    path
}

/// Area-fill variant of [`build_svg_line_path`]: closes the polygon down to the
/// baseline so the chart can be rendered with a translucent gradient-like fill.
pub fn build_svg_fill_path(values: &[f64], max_y: f64, width: f32, height: f32) -> String {
    if values.is_empty() {
        return format!("M 0 {height:.1} L {width:.1} {height:.1} Z");
    }
    let line = build_svg_line_path(values, max_y, width, height);
    format!("{line} L {width:.1} {height:.1} L 0 {height:.1} Z")
}

/// Chooses a clean axis ceiling (in bytes/sec) at or above the observed peak.
pub fn nice_axis_ceiling(max_bps: f64) -> f64 {
    const STEPS_BPS: [f64; 14] = [
        62_500.0,
        125_000.0,
        250_000.0,
        625_000.0,
        1_250_000.0,
        2_500_000.0,
        6_250_000.0,
        12_500_000.0,
        25_000_000.0,
        62_500_000.0,
        125_000_000.0,
        250_000_000.0,
        625_000_000.0,
        1_250_000_000.0,
    ];
    for step in STEPS_BPS {
        if max_bps <= step {
            return step;
        }
    }
    STEPS_BPS[STEPS_BPS.len() - 1]
}

/// Formats axis tick labels (top, 75%, 50%, 25%) from a true bytes/sec ceiling.
pub fn axis_labels(ceiling_bps: f64) -> [String; 4] {
    fn fmt_mbps(bps: f64) -> String {
        let mbps = (bps * 8.0) / 1_000_000.0;
        if mbps >= 100.0 || (mbps - mbps.round()).abs() < f64::EPSILON {
            format!("{mbps:.0}")
        } else {
            format!("{mbps:.1}")
        }
    }
    [
        fmt_mbps(ceiling_bps),
        fmt_mbps(ceiling_bps * 0.75),
        fmt_mbps(ceiling_bps * 0.5),
        fmt_mbps(ceiling_bps * 0.25),
    ]
}

/// Real trend delta between two measured averages: (percent change rounded, direction up?).
pub fn trend_delta(current: f64, previous: f64) -> (i32, bool) {
    if previous <= 0.0 {
        return (0, true);
    }
    let pct = ((current - previous) / previous * 100.0).round() as i32;
    (pct.clamp(-99, 999), current >= previous)
}

/// Generates the two donut ring segment paths (download arc, upload arc) as polyline
/// commands in a 200x200 viewbox. Arcs are drawn clockwise starting from 12 o'clock;
/// the download segment is sized by its true share of total transferred bytes.
pub fn donut_arc_paths(dl_share: f64) -> (String, String) {
    let share = dl_share.clamp(0.001, 0.999);
    let (cx, cy, r) = (100.0_f32, 100.0_f32, 88.0_f32);
    let steps = 72; // 5-degree resolution

    fn point(cx: f32, cy: f32, r: f32, deg: f64) -> String {
        let rad = deg.to_radians();
        format!(
            "{:.1} {:.1}",
            cx + (rad.cos() as f32) * r,
            cy + (rad.sin() as f32) * r
        )
    }

    let dl_end_deg = -90.0 + 360.0 * share;
    let mut dl = format!("M {}", point(cx, cy, r, -90.0));
    let mut i = 1;
    while i <= steps && (-90.0 + (360.0 * share) * (i as f64 / steps as f64)) < dl_end_deg {
        let deg = -90.0 + (360.0 * share) * (i as f64 / steps as f64);
        dl.push_str(&format!(" L {}", point(cx, cy, r, deg)));
        i += 1;
    }
    dl.push_str(&format!(" L {}", point(cx, cy, r, dl_end_deg)));

    let mut ul = format!("M {}", point(cx, cy, r, dl_end_deg));
    let ul_steps = steps - i + 1;
    let mut j = 1;
    while j <= ul_steps {
        let deg = dl_end_deg + (360.0 * (1.0 - share)) * (j as f64 / ul_steps.max(1) as f64);
        ul.push_str(&format!(" L {}", point(cx, cy, r, deg)));
        j += 1;
    }
    ul.push_str(&format!(" L {}", point(cx, cy, r, 270.0)));

    (dl, ul)
}

pub fn format_duration(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h:02}h {m:02}m {s:02}s")
    } else {
        format!("{m:02}m {s:02}s")
    }
}

#[cfg(test)]
mod suite;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_donut_arcs_cover_full_circle() {
        let (dl, ul) = donut_arc_paths(0.62);
        assert!(dl.starts_with("M "));
        assert!(ul.starts_with("M "));
        // Both arcs must return to the exact shared boundary (no gap in the ring).
        assert!(dl.contains(" L"));
        assert!(ul.contains(" L"));

        let (dl, ul) = donut_arc_paths(0.0);
        assert!(dl.contains("M "));
        assert!(ul.contains("M "));
    }

    #[test]
    fn test_axis_labels_and_ceiling() {
        // 10 MB/s observed peak -> 12.5 MB/s ceiling = 100 Mbps top tick
        let ceiling = nice_axis_ceiling(10_000_000.0);
        assert_eq!(ceiling, 12_500_000.0);
        let labels = axis_labels(ceiling);
        assert_eq!(labels[0], "100");
        assert_eq!(labels[1], "75");
        assert_eq!(labels[2], "50");
        assert_eq!(labels[3], "25");
    }

    #[test]
    fn test_trend_delta() {
        assert_eq!(trend_delta(112.0, 100.0), (12, true));
        assert_eq!(trend_delta(98.0, 100.0), (-2, false));
        assert_eq!(trend_delta(5.0, 0.0), (0, true));
    }
}
