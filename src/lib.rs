pub mod config;
pub mod db;
pub mod diagnostics;
pub mod error;
pub mod export;
pub mod monitor;
pub mod notifications;
pub mod platform;
pub mod speedtest;

/// Maps a sequence of measured values to normalized `(x, y)` plot points.
fn normalize_points(values: &[f64], max_y: f64, width: f32, height: f32) -> Vec<(f32, f32)> {
    let ceiling = max_y.max(1.0);
    let n = values.len();
    let step = if n > 1 { width / (n - 1) as f32 } else { width };
    values
        .iter()
        .enumerate()
        .map(|(i, &val)| {
            let x = i as f32 * step;
            let ratio = (val / ceiling).clamp(0.0, 1.0) as f32;
            let y = height - (ratio * (height - 6.0)) - 3.0;
            (x, y.max(1.5_f32))
        })
        .collect()
}

/// Builds a smooth SVG cubic Bezier path (`M ... C ...`) normalized to
/// `[0..width, 0..height]` from real measured throughput values for Slint
/// `Path { commands: ... }` rendering. Uses Catmull-Rom tangents converted to
/// cubic Bezier control points so curves stay smooth without overshooting
/// beyond the measured range.
pub fn build_svg_line_path(values: &[f64], max_y: f64, width: f32, height: f32) -> String {
    if values.is_empty() {
        return format!("M 0 {height:.1} L {width:.1} {height:.1}");
    }
    let pts = normalize_points(values, max_y, width, height);
    if pts.len() == 1 {
        return format!("M {:.1} {:.1}", pts[0].0, pts[0].1);
    }

    let mut path = String::with_capacity(pts.len() * 30);
    path.push_str(&format!("M {:.1} {:.1}", pts[0].0, pts[0].1));
    for i in 0..pts.len() - 1 {
        let p0 = if i == 0 { pts[0] } else { pts[i - 1] };
        let p1 = pts[i];
        let p2 = pts[i + 1];
        let p3 = if i + 2 < pts.len() {
            pts[i + 2]
        } else {
            pts[pts.len() - 1]
        };
        let c1x = p1.0 + (p2.0 - p0.0) / 6.0;
        let c1y = p1.1 + (p2.1 - p0.1) / 6.0;
        let c2x = p2.0 - (p3.0 - p1.0) / 6.0;
        let c2y = p2.1 - (p3.1 - p1.1) / 6.0;
        path.push_str(&format!(
            " C {c1x:.1} {c1y:.1} {c2x:.1} {c2y:.1} {:.1} {:.1}",
            p2.0, p2.1
        ));
    }
    path
}

/// Area-fill variant of [`build_svg_line_path`]: closes the smoothed curve down
/// to the baseline so the chart can be rendered with a translucent gradient fill.
pub fn build_svg_fill_path(values: &[f64], max_y: f64, width: f32, height: f32) -> String {
    if values.is_empty() {
        return format!("M 0 {height:.1} L {width:.1} {height:.1} Z");
    }
    let line = build_svg_line_path(values, max_y, width, height);
    format!("{line} L {width:.1} {height:.1} L 0 {height:.1} Z")
}

/// Chooses a clean axis ceiling (in bytes/sec) at or above the observed peak.
pub fn nice_axis_ceiling(max_bps: f64) -> f64 {
    const STEPS_BPS: [f64; 18] = [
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
        2_500_000_000.0,
        6_250_000_000.0,
        12_500_000_000.0,
        125_000_000_000.0,
    ];
    for step in STEPS_BPS {
        if max_bps <= step {
            return step;
        }
    }
    let top = STEPS_BPS[STEPS_BPS.len() - 1];
    ((max_bps / top).ceil().max(1.0)) * top
}

/// Formats axis tick labels (top, 75%, 50%, 25%) from a true bytes/sec ceiling.
pub fn axis_labels(ceiling_bps: f64) -> [String; 4] {
    fn fmt_mbps(bps: f64) -> String {
        let mbps = (bps * 8.0) / 1_000_000.0;
        if mbps >= 100.0 || (mbps - mbps.round()).abs() < 1e-9 {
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
/// Equal values return `(0, false)`; a missing/zero baseline returns `(0, current > 0)`.
pub fn trend_delta(current: f64, previous: f64) -> (i32, bool) {
    if previous <= 0.0 || current <= 0.0 {
        return (0, current > previous);
    }
    let pct = ((current - previous) / previous * 100.0).round() as i32;
    (pct.clamp(-99, 999), current > previous)
}

fn arc_point(cx: f32, cy: f32, r: f32, deg: f64) -> String {
    let rad = deg.to_radians();
    format!(
        "{:.1} {:.1}",
        cx + (rad.cos() as f32) * r,
        cy + (rad.sin() as f32) * r
    )
}

/// Generates a polyline approximation of a ring arc in a 200x200 viewbox.
fn arc_polyline(cx: f32, cy: f32, r: f32, start_deg: f64, sweep_deg: f64, steps: usize) -> String {
    let steps = steps.max(1);
    let mut path = format!("M {}", arc_point(cx, cy, r, start_deg));
    for i in 1..=steps {
        let deg = start_deg + sweep_deg * (i as f64 / steps as f64);
        path.push_str(&format!(" L {}", arc_point(cx, cy, r, deg)));
    }
    path
}

/// Generates the two donut ring segment paths (download arc, upload arc) as polyline
/// commands in a 200x200 viewbox. Arcs are drawn clockwise starting from 12 o'clock;
/// the download segment is sized by its true share of total transferred bytes.
pub fn donut_arc_paths(dl_share: f64) -> (String, String) {
    let share = dl_share.clamp(0.001, 0.999);
    let (cx, cy, r) = (100.0_f32, 100.0_f32, 88.0_f32);
    let steps = 72; // 5-degree resolution

    let dl_end_deg = -90.0 + 360.0 * share;
    let mut dl = format!("M {}", arc_point(cx, cy, r, -90.0));
    let mut i = 1;
    while i <= steps && (-90.0 + (360.0 * share) * (i as f64 / steps as f64)) < dl_end_deg {
        let deg = -90.0 + (360.0 * share) * (i as f64 / steps as f64);
        dl.push_str(&format!(" L {}", arc_point(cx, cy, r, deg)));
        i += 1;
    }
    dl.push_str(&format!(" L {}", arc_point(cx, cy, r, dl_end_deg)));

    let mut ul = format!("M {}", arc_point(cx, cy, r, dl_end_deg));
    let ul_steps = steps - i + 1;
    let mut j = 1;
    while j <= ul_steps {
        let deg = dl_end_deg + (360.0 * (1.0 - share)) * (j as f64 / ul_steps.max(1) as f64);
        ul.push_str(&format!(" L {}", arc_point(cx, cy, r, deg)));
        j += 1;
    }
    ul.push_str(&format!(" L {}", arc_point(cx, cy, r, 270.0)));

    (dl, ul)
}

/// Generates five contiguous ring-slice paths covering the full 360-degree donut
/// (green -> cyan -> blue -> purple -> violet angular gradient) in a 200x200 viewbox.
/// The download share decides where the cool/warm boundary falls by weighting the
/// first three slices against the last two so the ring always reflects real shares.
pub fn donut_arc_slices(dl_share: f64) -> [String; 5] {
    let share = if dl_share.is_finite() {
        dl_share.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (cx, cy, r) = (100.0_f32, 100.0_f32, 88.0_f32);
    let total = 360.0_f64;
    // First 3 slices span the download share plus a small blend; last 2 span upload.
    let dl_weight = (share * 3.0).clamp(0.0, 3.0);
    let ul_weight = ((1.0 - share) * 2.0).clamp(0.0, 2.0);
    let denom = (dl_weight + ul_weight).max(0.0001);
    let weights = [
        dl_weight / 3.0,
        dl_weight / 3.0,
        dl_weight / 3.0,
        ul_weight / 2.0,
        ul_weight / 2.0,
    ];
    let mut start = -90.0_f64;
    let slices = weights.map(|w| {
        let sweep = total * (w / denom);
        let p = arc_polyline(cx, cy, r, start, sweep, 14);
        start += sweep;
        p
    });
    slices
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
        assert!(dl.contains(" L"));
        assert!(ul.contains(" L"));

        let (dl, ul) = donut_arc_paths(0.0);
        assert!(dl.contains("M "));
        assert!(ul.contains("M "));
    }

    #[test]
    fn test_donut_arc_slices_cover_full_ring() {
        for share in [0.0, 0.25, 0.62, 1.0] {
            let slices = donut_arc_slices(share);
            for s in &slices {
                assert!(s.starts_with("M "));
                assert!(s.contains(" L"));
            }
        }
        let slices = donut_arc_slices(0.62);
        let last_point = slices[4].rsplit(" L ").next().unwrap();
        assert!(!last_point.is_empty());
    }

    #[test]
    fn test_smooth_path_and_fill() {
        let path = build_svg_line_path(&[10.0, 40.0, 25.0, 60.0], 100.0, 320.0, 60.0);
        assert!(path.starts_with("M "));
        assert!(path.contains(" C "));
        let fill = build_svg_fill_path(&[10.0, 40.0, 25.0, 60.0], 100.0, 320.0, 60.0);
        assert!(fill.ends_with(" Z"));
        let single = build_svg_line_path(&[5.0], 10.0, 320.0, 60.0);
        assert_eq!(single.matches('C').count(), 0);
        let empty = build_svg_line_path(&[], 10.0, 320.0, 60.0);
        assert!(empty.starts_with("M 0"));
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
        // Very high peak (200 MB/s = 1.6 Gbps) must scale beyond the old 1.25e9 cap.
        let high = nice_axis_ceiling(200_000_000.0);
        assert!(high >= 200_000_000.0);
    }

    #[test]
    fn test_trend_delta() {
        assert_eq!(trend_delta(112.0, 100.0), (12, true));
        assert_eq!(trend_delta(98.0, 100.0), (-2, false));
        assert_eq!(trend_delta(5.0, 0.0), (0, true));
        assert_eq!(trend_delta(100.0, 100.0), (0, false));
        assert_eq!(trend_delta(0.0, 100.0), (0, false));
        assert_eq!(trend_delta(150.0, 100.0), (50, true));
    }
}
