use std::path::Path;

use arcana::launch::{plan_tool_with, spawn, LaunchDefaults, PrefixTool, ToolPaths};

use crate::app_state::set_notice;
use crate::{MainWindow, NoticeKind};

pub(crate) fn spawn_prepared_tool(
    window: &MainWindow,
    game: &arcana::model::Game,
    proton: &Path,
    tools: &ToolPaths,
    tool: PrefixTool,
    defaults: &LaunchDefaults,
    clear_notice: bool,
) {
    let plan = plan_tool_with(game, proton, tools, tool, defaults);
    match spawn(&plan) {
        Ok(mut spawned) => {
            if clear_notice {
                set_notice(window, NoticeKind::None, None);
            }
            std::thread::spawn(move || {
                let _ = spawned.child.wait();
            });
        }
        Err(_) => set_notice(window, NoticeKind::Start, plan.log_path.as_deref()),
    }
}
