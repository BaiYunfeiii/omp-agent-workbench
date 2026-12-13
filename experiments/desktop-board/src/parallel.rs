//! Independent session rows in the offline demo. No terminal control or live replies.
use super::*;

impl Ticket {
    pub(super) fn pending_count(&self) -> usize {
        self.sessions.iter().filter(|s| s.status == "reply").count()
    }

    fn apply_reply(&mut self, session: &str, question: &str) -> bool {
        if !self.parallel || question.is_empty() {
            return false;
        }
        let Some(s) = self.sessions.iter_mut().find(|s| {
            s.id == session
                && s.status == "reply"
                && s.question == question
                && !s.after_reply.is_empty()
        }) else {
            return false;
        };
        s.status = "running".into();
        s.summary = std::mem::take(&mut s.after_reply);
        s.notes.clear();
        s.topic.clear();
        s.question.clear();
        // Waiting for CI is local to one session. Other work is still running.
        self.live.col = usize::from(self.pending_count() == 0);
        true
    }
}

impl Story {
    // Carry the simulated TUI result through the nine independent playback snapshots.
    fn simulate(&mut self, id: &str, session: &str, question: &str) {
        for (_, items) in &mut self.scenes {
            if let Some(t) = items.iter_mut().find(|t| t.id == id) {
                t.apply_reply(session, question);
            }
        }
        let (note, items) = &mut self.scenes[0];
        *note = format!(
            "{} 件待我处理",
            items.iter().filter(|t| t.live.col == 0).count()
        );
    }
}

impl Session {
    pub(super) fn has_pending_topic(&self) -> bool {
        self.status == "reply" && !self.topic.is_empty()
    }
}

pub(super) fn progress(t: &Ticket) -> Div {
    let topics = t
        .sessions
        .iter()
        .filter(|s| s.has_pending_topic())
        .map(|s| s.topic.as_str())
        .collect::<Vec<_>>()
        .join("、");
    let count = |status| t.sessions.iter().filter(|s| s.status == status).count();
    let active = count("running");
    let waiting = count("waiting");
    let stacked = !topics.is_empty();
    let status_height = if stacked { 18. } else { 20. };
    let states = row()
        .h(px(status_height))
        .line_height(px(status_height))
        .gap(px(14.))
        .when(active > 0, |r| {
            r.child(
                row()
                    .flex_shrink_0()
                    .gap(px(5.))
                    .child(dot(7., rgb(0x376ad1)))
                    .child(label(format!("{active} 执行中"), 13., 0x2c58ab)),
            )
        })
        .when(waiting > 0, |r| {
            r.child(
                row()
                    .flex_shrink_0()
                    .gap(px(4.))
                    .child(icon("clock", 14., rgb(0x7748ac)))
                    .child(label(format!("{waiting} 等 CI"), 13., 0x70449c)),
            )
        });
    div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .mt(px(if stacked { 3. } else { 5. }))
        .gap(px(3.))
        .when(stacked, |v| {
            v.child(
                label(topics, 14., 0x4f6471)
                    .h(px(20.))
                    .line_height(px(20.))
                    .truncate(),
            )
        })
        .child(states)
}

fn group(name: &'static str, n: usize, reply: bool) -> Div {
    let (fg, bg) = if reply {
        (0x8b460b, 0xffeed6)
    } else {
        (0x516674, 0xeef3f7)
    };
    row()
        .mt(px(16.))
        .mb(px(8.))
        .h(px(22.))
        .gap(px(8.))
        .child(label(name, 15., 0x142f3b).font_weight(FontWeight::BOLD))
        .child(
            label(format!("{n}"), 12., fg)
                .font_weight(FontWeight::BOLD)
                .bg(rgb(bg))
                .line_height(px(20.))
                .rounded(px(5.))
                .px(px(7.)),
        )
}

fn state_badge(wait: bool) -> Div {
    let (name, fg, bg) = if wait {
        ("等待", 0x6b4198, 0xf0e9fb)
    } else {
        ("执行中", 0x2755ae, 0xe4edff)
    };
    row()
        .h(px(20.))
        .gap(px(4.))
        .px(px(7.))
        .rounded(px(5.))
        .bg(rgb(bg))
        .when(wait, |v| v.child(icon("clock", 12., rgb(fg))))
        .when(!wait, |v| v.child(dot(6., rgb(0x386bd3))))
        .child(label(name, 12., fg).line_height(px(18.)))
}

fn session_row(s: &Session, i: usize, cx: &mut Context<Board>) -> Stateful<Div> {
    let reply = s.status == "reply";
    let wait = s.status == "waiting";
    let (fg, bg, border, chip) = if reply {
        (0x91480a, 0xfff8ed, 0xf4dfbc, 0xffe7c0)
    } else if wait {
        (0x70449c, 0xf6f8fb, 0xe9eef4, 0xeee7fc)
    } else {
        (0x2959ac, 0xf6f8fb, 0xe9eef4, 0xe4edff)
    };
    let text = if reply {
        format!("去会话 {}", s.id)
    } else {
        "查看".to_string()
    };
    let selected = s.id.clone();
    row()
        .id(("parallel-row", i))
        .gap(px(13.))
        .h(px(68.))
        .px(px(14.))
        .bg(rgb(bg))
        .border_1()
        .border_color(rgb(border))
        .rounded(px(10.))
        .child(
            row()
                .size(px(34.))
                .flex_shrink_0()
                .justify_center()
                .rounded(px(18.))
                .bg(rgb(chip))
                .child(label(s.id.clone(), 13., fg).font_weight(FontWeight::BOLD)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(3.))
                .flex_1()
                .min_w_0()
                .child(
                    row()
                        .h(px(21.))
                        .gap(px(8.))
                        .child(label(s.title.clone(), 15., 0x172f3c).font_weight(FontWeight::BOLD))
                        .when(!reply, |r| r.child(state_badge(wait))),
                )
                .child(
                    label(
                        s.summary.clone(),
                        14.,
                        if reply { 0x394e59 } else { 0x536879 },
                    )
                    .truncate()
                    .line_height(px(21.)),
                ),
        )
        .child(
            button("open-session", text, reply, false)
                .min_w(px(if reply { 96. } else { 68. }))
                .on_click(cx.listener(move |b, _, _, c| {
                    b.reading = Some(selected.clone());
                    b.preview = Some(b.step);
                    c.notify();
                })),
        )
}

impl Board {
    pub(super) fn parallel_detail(
        &self,
        t: &Ticket,
        panel: Stateful<Div>,
        close: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        if let Some(s) = self
            .reading
            .as_ref()
            .and_then(|id| t.sessions.iter().find(|s| &s.id == id))
        {
            let reply = s.status == "reply";
            let (id, selected, question) = (t.id.clone(), s.id.clone(), s.question.clone());
            return panel
                .w(px(620.))
                .h(px(390.))
                .gap(px(12.))
                .child(
                    row()
                        .h(px(24.))
                        .gap(px(7.))
                        .child(icon("chat", 16., rgb(0x067768)))
                        .child(
                            label(format!("模拟终端   /   会话 {}", s.id), 14., 0x087768)
                                .font_weight(FontWeight::BOLD),
                        )
                        .child(div().flex_1())
                        .child(label(t.title.clone(), 13., 0x546c77)),
                )
                .child(
                    label(s.title.clone(), 20., 0x142f3b)
                        .line_height(px(28.))
                        .font_weight(FontWeight::BOLD),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .rounded(px(10.))
                        .bg(rgb(0x112e39))
                        .p(px(17.))
                        .gap(px(7.))
                        .flex_1()
                        .child(
                            label(s.summary.clone(), 16., 0xffffff).font_weight(FontWeight::BOLD),
                        )
                        .children(s.notes.iter().map(|(k, v)| {
                            row()
                                .gap(px(10.))
                                .items_start()
                                .child(label(k.clone(), 13., 0x93e5ce).w(px(64.)).flex_shrink_0())
                                .child(label(v.clone(), 14., 0xe4eff3).flex_1())
                        })),
                )
                .child(label(
                    if reply {
                        "离线演练 · 模拟在 OMP 中完成回复，不发送任何消息。"
                    } else {
                        "离线演练 · 只读预览，不会改变会话状态。"
                    },
                    13.,
                    0x536979,
                ))
                .child(
                    row()
                        .justify_end()
                        .gap(px(10.))
                        .child(
                            button("return", "返回详情", !reply, false)
                                .on_click(cx.listener(|b, _, _, c| b.back(c))),
                        )
                        .when(reply, |r| {
                            r.child(button("simulate", "模拟已回复", true, false).on_click(
                                cx.listener(move |b, _, _, c| {
                                    if b.preview.is_some()
                                        && b.reading.as_ref() == Some(&selected)
                                        && b.selected
                                            .is_some_and(|i| b.story.at(b.step).1[i].id == id)
                                    {
                                        b.story.simulate(&id, &selected, &question);
                                        b.back(c);
                                    }
                                }),
                            ))
                        }),
                );
        }
        let mut p = panel
            .w(px(828.))
            .gap_0()
            .px(px(24.))
            .py(px(20.))
            .rounded(px(16.))
            .child(
                row()
                    .gap(px(5.))
                    .h(px(28.))
                    .children(t.tags.iter().map(|v| tag(&self.story.colors, v, false)))
                    .child(div().flex_1())
                    .child(icon("chat", 14., rgb(0x667d8b)))
                    .child(
                        label(format!("{} 个并行会话", t.sessions.len()), 13., 0x576d7b)
                            .mr(px(12.)),
                    )
                    .child(close.h(px(28.))),
            )
            .child(
                label(t.title.clone(), 20., 0x142f3b)
                    .mt(px(3.))
                    .line_height(px(30.))
                    .font_weight(FontWeight::BOLD),
            )
            .child(
                label(format!("原始委托   {}", t.goal), 14., 0x536973)
                    .mt(px(1.))
                    .line_height(px(22.)),
            );
        let pending = t.pending_count();
        for (name, n, reply) in [
            ("等你回复", pending, true),
            (
                if pending == 0 {
                    "全部会话"
                } else {
                    "其他会话"
                },
                t.sessions.len() - pending,
                false,
            ),
        ] {
            if n == 0 {
                continue;
            }
            p = p.child(group(name, n, reply));
            for (position, (i, s)) in t
                .sessions
                .iter()
                .enumerate()
                .filter(|(_, s)| (s.status == "reply") == reply)
                .enumerate()
            {
                p = p.child(session_row(s, i, cx).when(position > 0, |v| v.mt(px(8.))));
            }
        }
        p
    }
}

#[cfg(test)]
mod tests {
    use super::{Relation, Story, Ticket};
    fn demo(story: &Story, step: usize) -> &Ticket {
        story.at(step).1.iter().find(|t| t.id == "T03").unwrap()
    }
    #[test]
    fn independent_sessions_keep_their_state_across_scenes() {
        for (a, b) in [(0, 1), (1, 0)] {
            let mut story = Story::load();
            let original = demo(&story, 0).clone();
            assert!(original.parallel && original.live.session.is_empty());
            assert_eq!(original.pending_count(), 2);
            assert_eq!(original.card_height(), 118.);
            assert_eq!(original.sessions.len(), 4);
            assert!(
                original
                    .sessions
                    .iter()
                    .all(|s| s.kind == Relation::Parallel)
            );
            let first = &original.sessions[a];
            let second = &original.sessions[b];
            for (ticket, session, q) in [
                ("T01", &first.id, &first.question),
                ("T03", &first.id, &second.question),
                ("T03", &original.sessions[3].id, &first.question),
            ] {
                story.simulate(ticket, session, q);
                assert_eq!(demo(&story, 0), &original);
            }
            for _ in 0..2 {
                story.simulate("T03", &first.id, &first.question);
                for frame in 0..=story.scenes.len() {
                    let t = demo(&story, frame);
                    assert_eq!((t.pending_count(), t.live.col), (1, 0));
                    assert_eq!(t.card_height(), 118.);
                    assert_eq!(t.sessions[a].summary, first.after_reply);
                    assert_eq!(&t.sessions[b], second);
                    assert_eq!(t.sessions[2..], original.sessions[2..]);
                }
            }
            story.simulate("T03", &second.id, &second.question);
            for frame in 0..=story.scenes.len() {
                let t = demo(&story, frame);
                assert_eq!(
                    (t.pending_count(), t.live.col, t.live.waiting),
                    (0, 1, false)
                );
                assert_eq!(t.card_height(), super::CARD_H);
                assert_eq!(t.sessions[2..], original.sessions[2..]);
                assert_eq!(
                    t.sessions.iter().filter(|s| s.status == "running").count(),
                    3
                );
            }
            assert_eq!(story.at(0).0, "4 件待我处理");
        }
    }
}
