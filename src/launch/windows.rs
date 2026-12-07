use std::process::Command;

pub(super) struct VisibleWindow {
    pub(super) pid: u32,
    pub(super) width: u32,
    pub(super) height: u32,
}

#[cfg(unix)]
pub(super) fn visible_windows_for_pids(target_pids: &[u32]) -> Vec<VisibleWindow> {
    if let Some(text) = command_stdout(
        "kdotool",
        &[
            "search",
            "--name",
            ".*",
            "getwindowpid",
            "%@",
            "getwindowname",
            "%@",
            "getwindowgeometry",
            "%@",
        ],
    ) {
        let kde_windows = parse_kdotool_dump(&text);
        if !kde_windows.is_empty() {
            return kde_windows;
        }
    }
    x11_windows_for_pids(target_pids)
}

pub(super) fn parse_kdotool_dump(text: &str) -> Vec<VisibleWindow> {
    let lines: Vec<&str> = text.lines().collect();
    let count = lines
        .iter()
        .filter(|line| line.starts_with("Window {"))
        .count();
    if count == 0 || lines.len() < count * 2 + count * 3 {
        return Vec::new();
    }
    let geometry_at = count * 2;
    let mut windows = Vec::new();
    for index in 0..count {
        let Some(pid) = lines[index].trim().parse::<u32>().ok() else {
            continue;
        };
        let Some(line) = lines.get(geometry_at + index * 3 + 2) else {
            continue;
        };
        let Some((width, height)) = parse_geometry_line(line) else {
            continue;
        };
        windows.push(VisibleWindow { pid, width, height });
    }
    windows
}

fn parse_geometry_line(line: &str) -> Option<(u32, u32)> {
    let rest = line.trim().strip_prefix("Geometry:")?.trim();
    let (width, height) = rest.split_once('x')?;
    let width: f64 = width.trim().parse().ok()?;
    let height: f64 = height.trim().parse().ok()?;
    if !width.is_finite() || !height.is_finite() || width < 1.0 || height < 1.0 {
        return None;
    }
    Some((width.round() as u32, height.round() as u32))
}

#[cfg(unix)]
fn x11_windows_for_pids(target_pids: &[u32]) -> Vec<VisibleWindow> {
    let Some(list) = command_stdout("xprop", &["-root", "_NET_CLIENT_LIST"]) else {
        return Vec::new();
    };
    let mut windows = Vec::new();
    for token in list.split_whitespace() {
        let id = token.trim_end_matches(',');
        if !id.starts_with("0x") {
            continue;
        }
        let Some(pid_text) = command_stdout("xdotool", &["getwindowpid", id]) else {
            continue;
        };
        let Ok(pid) = pid_text.trim().parse::<u32>() else {
            continue;
        };
        if !target_pids.is_empty() && !target_pids.contains(&pid) {
            continue;
        }
        if let Some(state) = command_stdout("xprop", &["-id", id, "WM_STATE"]) {
            if state.contains("Iconic") {
                continue;
            }
        }
        let Some(geometry) = command_stdout("xdotool", &["getwindowgeometry", id]) else {
            continue;
        };
        let Some((width, height)) = geometry.lines().find_map(parse_geometry_line) else {
            continue;
        };
        windows.push(VisibleWindow { pid, width, height });
    }
    windows
}

#[cfg(unix)]
fn command_stdout(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if output.stdout.is_empty() {
        return None;
    }
    String::from_utf8(output.stdout).ok()
}
