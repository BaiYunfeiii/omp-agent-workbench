//! One task and one attempt at a time. The card list never loads trace bodies.
use super::*;
use serde::Deserialize;

const RED: u32 = 0xa53024;
fn clock(ms: i64, fmt: &str) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|d| d.with_timezone(&chrono::Local).format(fmt).to_string())
        .unwrap_or_else(|| "—".to_owned())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct History {
    attempts: Vec<Report>,
    legacy_stage: Option<String>,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Event {
    time_ms: i64,
    level: String,
    message: String,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpenFacts {
    code: String,
    endpoint: String,
    http_status: u16,
    fact: Option<String>,
    launch_id: Option<String>,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub(super) local_file: Option<String>,
    open: Option<OpenFacts>,
    diagnostic_id: String,
    time_ms: i64,
    component: String,
    stage: String,
    reason: String,
    next: String,
    code: String,
    elapsed_ms: u64,
    exit_code: Option<i64>,
    os_error: Option<i32>,
    line: Option<usize>,
    column: Option<usize>,
    bytes: Option<usize>,
    hint: Option<String>,
    events: Vec<Event>,
}

impl Report {
    fn technical(&self) -> String {
        let mut lines = vec![
            format!("time={}", clock(self.time_ms, "%Y-%m-%d %H:%M:%S%.3f %:z")),
            format!("component={}    code={}", self.component, self.code),
            format!("elapsedMs={}", self.elapsed_ms),
        ];
        if let Some(open) = &self.open {
            let endpoint = if open.endpoint == "question" {
                "/v2/questions/{id}/open".into()
            } else {
                format!("/v2/board/{}", open.endpoint)
            };
            lines.push(format!("POST {endpoint}    HTTP {}", open.http_status));
            lines.push(format!("openCode={}", open.code));
            if let Some(f) = &open.fact {
                lines.push(f.clone())
            }
            if let Some(id) = &open.launch_id {
                lines.push(format!("launchDiagnosticId={id}"))
            }
        }
        if let Some(n) = self.exit_code {
            lines.push(format!("exitCode={n}"))
        }
        if let Some(n) = self.os_error {
            lines.push(format!("osError={n}"))
        }
        if let Some(n) = self.bytes {
            lines.push(format!("responseBytes={n}"))
        }
        if let (Some(l), Some(c)) = (self.line, self.column) {
            lines.push(format!("line={l}    column={c}"))
        }
        if let Some(h) = &self.hint {
            lines.push(format!("hint={h}"))
        }
        lines.push(format!("diagnosticId={}", self.diagnostic_id));
        lines.join("\n")
    }

    fn clipboard(&self) -> String {
        let mut lines = vec![
            format!("OMP 工作台 · {}", self.stage),
            self.reason.clone(),
            self.next.clone(),
        ];
        for e in &self.events {
            lines.push(format!(
                "{}  {}  {}",
                clock(e.time_ms, "%H:%M:%S%.3f"),
                e.level,
                e.message
            ));
        }
        lines.push(self.technical());
        lines.join("\n")
    }
}

pub(super) struct Dialog {
    ticket: String,
    // Only the action that just failed knows the exact session. History
    // is ticket-scoped and must never guess or include this in a report.
    session: Option<String>,
    id_copied: bool,
    title: String,
    summary: Option<String>,
    nonce: uuid::Uuid,
    result: Option<Result<History, Problem>>,
    current: Option<usize>,
    more: bool,
    list: bool,
    copied: bool,
    scroll: ScrollHandle,
}
impl Dialog {
    pub(super) fn for_open(
        ticket: String,
        title: String,
        session: Option<String>,
        report: Box<Report>,
    ) -> Self {
        let title = match &session {
            Some(id) => format!("会话 {} · {title}", short_id(id)),
            None => title,
        };
        Self {
            ticket,
            session,
            id_copied: false,
            title,
            nonce: uuid::Uuid::new_v4(),
            summary: None,
            result: Some(Ok(History {
                attempts: vec![*report],
                legacy_stage: None,
            })),
            current: Some(0),
            more: false,
            list: false,
            copied: false,
            scroll: ScrollHandle::new(),
        }
    }
    fn history(&self) -> Option<&History> {
        self.result.as_ref()?.as_ref().ok()
    }
    fn selected(&self) -> Option<&Report> {
        self.history()?.attempts.get(self.current?)
    }
    fn fallback(&self) -> (String, String) {
        let title = self
            .summary
            .clone()
            .unwrap_or_else(|| "本次失败没有详细记录".into());
        match &self.result {
            Some(Ok(h)) if h.legacy_stage.is_some() => (
                title,
                format!(
                    "最后记录的是{}阶段。可在本机日志中查找线索。",
                    h.legacy_stage.as_deref().unwrap()
                ),
            ),
            Some(Ok(_)) => (title, "可在本机日志中查找线索。".into()),
            Some(Err(problem)) => (
                self.summary
                    .clone()
                    .unwrap_or_else(|| "暂时无法读取日志".into()),
                problem.message().to_owned(),
            ),
            None => ("正在读取日志…".into(), String::new()),
        }
    }
    fn copy_text(&self) -> String {
        if let Some(report) = self.selected() {
            return report.clipboard();
        }
        let (title, detail) = self.fallback();
        format!(
            "OMP 工作台 · 任务尾号 {}\n{title}\n{detail}",
            short_id(&self.ticket)
        )
    }

    fn body(&self, cx: &Context<Board>) -> Stateful<Div> {
        let mut body = column()
            .id("diagnostic-scroll")
            .min_h_0()
            .flex_shrink()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .p(px(20.))
            .gap(px(12.));
        let mut meta = row().gap(px(12.)).flex_shrink_0().child(
            text(self.title.clone(), 15., INK)
                .font_weight(FontWeight::BOLD)
                .truncate()
                .flex_1()
                .min_w_0(),
        );
        if let Some(h) = self.history()
            && (h.attempts.len() > 1 || (self.current.is_none() && !h.attempts.is_empty()))
        {
            let label = if let Some(r) = self.selected() {
                let which = if self.current == Some(0) && self.summary.is_some() {
                    "最近一次"
                } else {
                    "较早记录"
                };
                format!("{which} · {}  ▾", clock(r.time_ms, "%m-%d %H:%M:%S"))
            } else {
                "历史错误  ▾".into()
            };
            meta = meta.child(
                row()
                    .id("attempts")
                    .cursor_pointer()
                    .gap(px(8.))
                    .px(px(10.))
                    .h(px(31.))
                    .rounded(px(7.))
                    .border_1()
                    .border_color(rgb(0xdce5eb))
                    .child(text(label, 13., INK))
                    .on_click(cx.listener(|b, _, _, cx| {
                        if let Some(d) = &mut b.errors {
                            d.list = !d.list;
                            cx.notify()
                        }
                    })),
            );
        }
        body = body.child(meta);
        if self.list
            && let Some(h) = self.history()
        {
            let choices = column()
                .id("attempt-list")
                .max_h(px(164.))
                .overflow_y_scroll()
                .flex_shrink_0()
                .rounded(px(7.))
                .border_1()
                .border_color(rgb(0xdbe5eb))
                .children(h.attempts.iter().enumerate().map(|(i, r)| {
                    row()
                        .id(("attempt", i))
                        .cursor_pointer()
                        .px(px(10.))
                        .h(px(34.))
                        .flex_shrink_0()
                        .bg(rgb(if Some(i) == self.current {
                            0xe3f3ef
                        } else {
                            0xffffff
                        }))
                        .gap(px(12.))
                        .hover(|s| s.bg(rgb(0xf1f7f8)))
                        .child(text(clock(r.time_ms, "%m-%d %H:%M:%S"), 13., MUTED))
                        .child(
                            text(r.reason.clone(), 13., INK)
                                .flex_1()
                                .min_w_0()
                                .truncate(),
                        )
                        .child(text(
                            r.diagnostic_id.chars().take(8).collect::<String>(),
                            12.,
                            MUTED,
                        ))
                        .on_click(cx.listener(move |b, _, _, cx| {
                            if let Some(d) = &mut b.errors {
                                d.current = Some(i);
                                d.more = false;
                                d.list = false;
                                d.copied = false;
                                d.scroll.set_offset(Point::default());
                                cx.notify();
                            }
                        }))
                }));
            body = body.child(choices);
        }
        let Some(report) = self.selected() else {
            let (title, detail) = self.fallback();
            return body.child(
                column()
                    .p(px(15.))
                    .rounded(px(9.))
                    .bg(rgb(0xf3f6f8))
                    .gap(px(6.))
                    .child(text(title, 17., INK).font_weight(FontWeight::BOLD))
                    .child(text(detail, 14., MUTED).whitespace_normal()),
            );
        };
        let elapsed = if report.elapsed_ms < 1000 {
            format!("{} 毫秒", report.elapsed_ms)
        } else {
            format!("{:.2} 秒", report.elapsed_ms as f64 / 1000.)
        };
        body = body
            .child(
                column()
                    .flex_shrink_0()
                    .p(px(15.))
                    .gap(px(4.))
                    .rounded(px(9.))
                    .bg(rgb(0xfff4f1))
                    .border_1()
                    .border_color(rgb(0xf6d7cf))
                    .child(
                        text(report.reason.clone(), 19., RED)
                            .font_weight(FontWeight::BOLD)
                            .line_height(px(27.))
                            .whitespace_normal(),
                    )
                    .child(text(report.next.clone(), 14., MUTED).whitespace_normal()),
            )
            .child(
                row()
                    .flex_shrink_0()
                    .child(text("相关日志", 14., INK).font_weight(FontWeight::BOLD))
                    .child(div().flex_1())
                    .child(text(format!("{} · {elapsed}", report.stage), 13., MUTED)),
            )
            .child(
                column()
                    .flex_shrink_0()
                    .rounded(px(9.))
                    .overflow_hidden()
                    .border_1()
                    .border_color(rgb(0xdce5eb))
                    .children(report.events.iter().enumerate().map(|(i, e)| {
                        let failed = e.level == "ERROR";
                        row()
                            .px(px(11.))
                            .py(px(8.))
                            .gap(px(10.))
                            .flex_shrink_0()
                            .when(i > 0, |r| r.border_t_1().border_color(rgb(0xe8eef2)))
                            .bg(rgb(if failed { 0xfff2ec } else { 0xffffff }))
                            .when(failed, |r| r.border_l_2().border_color(rgb(0xc2493e)))
                            .child(
                                text(clock(e.time_ms, "%H:%M:%S%.3f"), 13., MUTED)
                                    .font_family("Consolas")
                                    .w(px(99.))
                                    .flex_shrink_0(),
                            )
                            .child(
                                text(e.level.clone(), 13., if failed { RED } else { MUTED })
                                    .font_family("Consolas")
                                    .w(px(54.))
                                    .flex_shrink_0(),
                            )
                            .child(
                                text(e.message.clone(), 13., if failed { RED } else { INK })
                                    .flex_1()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .when(failed, |t| t.font_weight(FontWeight::BOLD)),
                            )
                    })),
            )
            .child(
                row()
                    .id("technical-toggle")
                    .cursor_pointer()
                    .flex_shrink_0()
                    .child(text(
                        if self.more {
                            "▾ 技术细节"
                        } else {
                            "▸ 技术细节"
                        },
                        13.,
                        MUTED,
                    ))
                    .on_click(cx.listener(|b, _, _, cx| {
                        if let Some(d) = &mut b.errors {
                            d.more = !d.more;
                            cx.notify()
                        }
                    })),
            );
        if self.more {
            body = body.child(
                text(
                    match &report.local_file {
                        Some(path) => {
                            format!("{}\n原文件（仅本机显示）\n{path}", report.technical())
                        }
                        None => report.technical(),
                    },
                    13.,
                    INK,
                )
                .font_family("Consolas")
                .flex_shrink_0()
                .p(px(10.))
                .rounded(px(8.))
                .bg(rgb(0xf3f6f8))
                .whitespace_normal(),
            );
        }
        body
    }

    pub(super) fn render(&self, from_detail: bool, cx: &Context<Board>) -> Div {
        let close = |b: &mut Board, w: &mut Window, cx: &mut Context<Board>| {
            b.errors = None;
            b.focus.focus(w);
            cx.notify();
        };
        let id = match self.selected() {
            Some(r) => format!(
                "诊断编号  {}",
                r.diagnostic_id.chars().take(8).collect::<String>()
            ),
            None => format!("任务尾号  {}", short_id(&self.ticket)),
        };
        let copy = self.result.is_some();
        let panel = column()
            .id("diagnostics")
            .occlude()
            .w(px(735.))
            .max_w(relative(0.94))
            .max_h(relative(0.94))
            .rounded(px(15.))
            .shadow_lg()
            .bg(rgb(0xffffff))
            .child(
                row()
                    .h(px(56.))
                    .px(px(22.))
                    .border_b_1()
                    .border_color(rgb(0xdce5eb))
                    .flex_shrink_0()
                    .child(
                        text(
                            if self.selected().is_some_and(|r| r.open.is_some()) {
                                "打开会话失败"
                            } else {
                                "错误详情"
                            },
                            17.,
                            INK,
                        )
                        .font_weight(FontWeight::BOLD),
                    )
                    .child(div().flex_1())
                    .child(
                        button("close-diagnostics", "×", None, true)
                            .on_click(cx.listener(move |b, _, w, cx| close(b, w, cx))),
                    ),
            )
            .child(self.body(cx))
            .child(
                row()
                    .gap(px(9.))
                    .px(px(22.))
                    .py(px(14.))
                    .border_t_1()
                    .border_color(rgb(0xdce5eb))
                    .flex_shrink_0()
                    .child(text(id, 13., MUTED))
                    .child(div().flex_1())
                    .when_some(self.session.clone(), |r, session| {
                        r.child(
                            button(
                                "copy-open-session-id",
                                if self.id_copied {
                                    "已复制 ID"
                                } else {
                                    "复制会话 ID"
                                },
                                None,
                                true,
                            )
                            .on_click(cx.listener(
                                move |b, _, _, cx| {
                                    if let Some(d) = &mut b.errors
                                        && d.session.as_ref() == Some(&session)
                                    {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            session.clone(),
                                        ));
                                        d.id_copied = true;
                                        d.copied = false;
                                        cx.notify();
                                    }
                                },
                            )),
                        )
                    })
                    .when(matches!(self.result, Some(Err(_))), |r| {
                        r.child(
                            button("retry-diagnostics", "重新读取", None, true).on_click(
                                cx.listener(|b, _, w, cx| {
                                    if let Some(d) = &b.errors {
                                        b.view_errors(d.ticket.clone(), w, cx)
                                    }
                                }),
                            ),
                        )
                    })
                    .child(
                        button(
                            "copy-diagnostics",
                            if self.copied {
                                "已复制"
                            } else {
                                "复制诊断信息"
                            },
                            Some(TEAL),
                            copy,
                        )
                        .on_click(cx.listener(move |b, _, _, cx| {
                            if copy && let Some(d) = &mut b.errors {
                                cx.write_to_clipboard(ClipboardItem::new_string(d.copy_text()));
                                d.copied = true;
                                d.id_copied = false;
                                cx.notify()
                            }
                        })),
                    )
                    .child(
                        button(
                            "done-diagnostics",
                            if from_detail {
                                "返回任务"
                            } else {
                                "关闭"
                            },
                            None,
                            true,
                        )
                        .on_click(cx.listener(move |b, _, w, cx| close(b, w, cx))),
                    ),
            );
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("diagnostics-backdrop")
                    .occlude()
                    .absolute()
                    .inset_0()
                    .bg(rgba(0x152a405c))
                    .on_click(cx.listener(move |b, _, w, cx| close(b, w, cx))),
            )
            .child(panel)
    }
}

impl Board {
    pub(super) fn view_errors(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ticket) = self.tickets().iter().find(|t| t.id == id) else {
            return;
        };
        let nonce = uuid::Uuid::new_v4();
        self.errors = Some(Dialog {
            session: None,
            id_copied: false,
            ticket: id.clone(),
            nonce,
            title: ticket.name().to_owned(),
            // A history row may predate a failed attempt whose diagnostic write
            // was rejected. Show the gap before allowing an explicit selection.
            summary: ticket
                .current_error
                .then(|| ticket.error_summary.clone())
                .flatten(),
            current: (ticket.state != "failed" || ticket.current_error).then_some(0),
            list: false,
            copied: false,
            more: false,
            result: None,
            scroll: ScrollHandle::new(),
        });
        self.focus.focus(window);
        cx.notify();
        let Some(client) = self.client.clone() else {
            return;
        };
        let executor = cx.background_executor().clone();
        cx.spawn(async move |board, cx| {
            let result = executor.spawn(async move { client.diagnostics(&id) }).await;
            let _ = board.update(cx, |b, cx| {
                if let Some(d) = b.errors.as_mut().filter(|d| d.nonce == nonce) {
                    if d.summary.is_some()
                        && let Ok(history) = &result
                    {
                        d.current = history
                            .attempts
                            .iter()
                            .position(|r| r.component != "session_open");
                    }
                    d.result = Some(result);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn error_button(&self, ticket: &Ticket, cx: &Context<Self>) -> Stateful<Div> {
        let id = ticket.id.clone();
        button(
            SharedString::from(format!("diagnostics-{id}")),
            if ticket.has_failure() {
                "查看错误"
            } else {
                "历史错误"
            },
            None,
            true,
        )
        .h(px(27.))
        .px(px(9.))
        .text_color(rgb(RED))
        .on_click(cx.listener(move |b, e: &ClickEvent, w, cx| {
            cx.stop_propagation();
            if e.click_count() == 1 {
                b.view_errors(id.clone(), w, cx)
            }
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::{Dialog, History, ScrollHandle};
    use serde_json::json;

    #[test]
    fn local_path_is_visible_only_on_this_machine() {
        let report:super::Report=serde_json::from_value(json!({
          "diagnosticId":"sample","timeMs":100,"component":"session_open","stage":"核对文件",
          "reason":"找不到原会话文件","next":"找回原文件","code":"resume","elapsedMs":12,"osError":2,
          "localFile":"PRIVATE-PATH","events":[],
          "open":{"endpoint":"reopen","httpStatus":409,"code":"journal_missing"}
        })).unwrap();
        let text = report.clipboard();
        assert!(
            text.contains("HTTP 409")
                && text.contains("openCode=journal_missing")
                && text.contains("osError=2")
        );
        assert!(!text.contains("PRIVATE-PATH"));
        let session = "71c93cff-8b35-44d5-8aa4-613bc81aef33";
        let dialog = Dialog::for_open(
            "ticket-id".into(),
            "title".into(),
            Some(session.into()),
            Box::new(report),
        );
        assert_eq!(dialog.session.as_deref(), Some(session));
        assert!(dialog.title.contains("…c81aef33"));
        assert!(!dialog.copy_text().contains(session));
    }

    #[test]
    fn copy_contains_only_the_selected_attempt_and_no_card_text() {
        let history: History = serde_json::from_value(json!({
            "attempts": (["latest", "previous"]).map(|id| json!({
                "diagnosticId":id, "timeMs":100, "component":"router",
                "reason":format!("{id}-reason"), "next":"check settings", "stage":"分派",
                "code":"exit", "exitCode":29, "elapsedMs":93,
                "events":[{"timeMs":100,"level":"ERROR","message":format!("{id}-event")}],
                "title":"PRIVATE", "output":"PRIVATE"
            }))
        }))
        .unwrap();
        let mut dialog = Dialog {
            session: None,
            id_copied: false,
            ticket: "PRIVATE".into(),
            title: "PRIVATE".into(),
            summary: None,
            result: Some(Ok(history)),
            nonce: uuid::Uuid::new_v4(),
            current: Some(0),
            more: false,
            list: false,
            copied: false,
            scroll: ScrollHandle::new(),
        };
        assert!(dialog.copy_text().contains("latest-event"));
        dialog.current = Some(1);
        let copy = dialog.copy_text();
        assert!(copy.contains("previous-event") && copy.contains("diagnosticId=previous"));
        assert!(copy.contains("exitCode=29") && copy.contains("previous-reason"));
        assert!(!copy.contains("latest") && !copy.contains("PRIVATE"));
        dialog.current = None;
        assert!(dialog.selected().is_none());
        assert!(!dialog.copy_text().contains("latest-event"));
        assert!(dialog.copy_text().contains("没有详细记录"));
    }
}
