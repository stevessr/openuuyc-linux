use crate::diagnostics::overlay::{Snapshot, request, view_lines};

#[derive(Default)]
pub(super) struct Panel {
    pending: Option<tokio::sync::oneshot::Receiver<Snapshot>>,
    lines: Vec<String>,
}

impl Panel {
    pub(super) fn draw(&mut self, ui: &mut egui::Ui) {
        use tokio::sync::oneshot::error::TryRecvError;
        if let Some(rx) = self.pending.as_mut() {
            match rx.try_recv() {
                Ok(snapshot) => {
                    self.lines = view_lines(&snapshot);
                    self.pending = None;
                }
                Err(TryRecvError::Closed) => {
                    self.lines = vec!["无法启动组网查询".into()];
                    self.pending = None;
                }
                Err(TryRecvError::Empty) => ui
                    .ctx()
                    .request_repaint_after(std::time::Duration::from_millis(100)),
            }
        }
        super::section(ui, "本地组网");
        super::settings_card(ui, |ui| {
            ui.label("EasyTier / Tailscale 节点路径，不代表当前 UU 串流路径。");
            if ui
                .add_enabled(
                    self.pending.is_none(),
                    crate::ui::controls::secondary(if self.pending.is_some() {
                        "查询中…"
                    } else {
                        "刷新组网状态"
                    }),
                )
                .clicked()
            {
                self.lines.clear();
                match request() {
                    Ok(rx) => {
                        self.pending = Some(rx);
                        ui.ctx().request_repaint();
                    }
                    Err(_) => self.lines = vec!["无法启动组网查询".into()],
                }
            }
            for line in &self.lines {
                ui.label(line);
            }
        });
    }
}
