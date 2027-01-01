use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use imp_admin::{
    AdminStream, Command, Endpoint, Message, Node, PROTOCOL_VERSION, Reply, Request, Status,
};
use ratatui::{
    Frame,
    layout::{Constraint, Layout},
    style::{Modifier, Style},
    widgets::{Block, Paragraph, Row, Table, TableState},
};
use tokio::{sync::watch, time};

const REFRESH: Duration = Duration::from_secs(1);
pub(super) const REQUEST_TIMEOUT: Duration = Duration::from_secs(3);

pub(super) enum State {
    Connecting,
    Online {
        status: Status,
        nodes: Vec<Node>,
        log: Vec<String>,
        log_before: Option<u64>,
    },
    Disconnected(String),
}

pub(super) async fn watch(endpoint: Endpoint, updates: watch::Sender<State>) {
    while !updates.is_closed() {
        match session(&endpoint, &updates).await {
            Ok(()) => return,
            Err(error) => {
                if updates
                    .send(State::Disconnected(format!("{error:#}")))
                    .is_err()
                {
                    return;
                }
            }
        }
        time::sleep(REFRESH).await;
    }
}

async fn session(endpoint: &Endpoint, updates: &watch::Sender<State>) -> Result<()> {
    let stream = time::timeout(REQUEST_TIMEOUT, imp_admin::connect(endpoint))
        .await?
        .with_context(|| format!("Cannot connect to {}", endpoint.address()))?;
    let mut client = Client { stream, id: 0 };
    loop {
        let state = time::timeout(REQUEST_TIMEOUT, snapshot(&mut client)).await??;
        if updates.send(state).is_err() {
            return Ok(());
        }
        time::sleep(REFRESH).await;
    }
}

pub(super) struct Client {
    pub(super) stream: AdminStream,
    id: u64,
}

impl Client {
    pub(super) async fn connect(endpoint: &Endpoint) -> Result<Self> {
        let stream = time::timeout(REQUEST_TIMEOUT, imp_admin::connect(endpoint)).await??;
        Ok(Self { stream, id: 0 })
    }

    pub(super) async fn request(&mut self, command: Command) -> Result<Result<Reply, String>> {
        self.id += 1;
        imp_admin::write_frame(
            &mut self.stream,
            &Message::Request(Request {
                version: PROTOCOL_VERSION,
                id: self.id,
                command,
            }),
        )
        .await?;
        match imp_admin::read_frame(&mut self.stream).await? {
            Some(Message::Response(response))
                if response.version == PROTOCOL_VERSION && response.id == self.id =>
            {
                Ok(response.result)
            }
            None => bail!("impd closed the admin connection"),
            _ => bail!("unexpected admin response"),
        }
    }
}

async fn snapshot(client: &mut Client) -> Result<State> {
    let Reply::Status(status) = client
        .request(Command::Status)
        .await?
        .map_err(|error| anyhow!(error))?
    else {
        bail!("expected a server status snapshot");
    };
    let Reply::Nodes(nodes) = client
        .request(Command::Nodes)
        .await?
        .map_err(|error| anyhow!(error))?
    else {
        bail!("expected a node snapshot");
    };
    let (log, log_before) = match client.request(Command::LogPage { before: None }).await? {
        Ok(Reply::LogPage(Some(page))) => (page.lines, page.before),
        Ok(Reply::LogPage(None)) => (vec!["No system log is configured.".to_owned()], None),
        Ok(_) => bail!("expected a system log tail"),
        Err(error) => (vec![error], None),
    };
    Ok(State::Online {
        status,
        nodes,
        log,
        log_before,
    })
}

pub(super) fn clean(value: &str) -> String {
    value.chars().filter(|ch| !ch.is_control()).collect()
}

#[derive(Default)]
pub(super) struct LogViewport {
    offset: usize,
    previous: Vec<String>,
}

impl LogViewport {
    pub(super) fn observe(&mut self, log: &[String]) {
        if self.offset > 0 {
            self.offset = self
                .offset
                .saturating_add(appended_lines(&self.previous, log));
        }
        self.previous = log.to_vec();
    }

    pub(super) fn scroll_up(&mut self, visible: usize, total: usize) {
        self.offset = self
            .offset
            .saturating_add(visible.max(1))
            .min(total.saturating_sub(visible));
    }

    pub(super) fn scroll_down(&mut self, visible: usize) {
        self.offset = self.offset.saturating_sub(visible.max(1));
    }

    pub(super) fn oldest(&mut self, visible: usize, total: usize) {
        self.offset = total.saturating_sub(visible);
    }

    pub(super) fn live(&mut self) {
        self.offset = 0;
    }

    pub(super) fn clamp(&mut self, visible: usize, total: usize) {
        self.offset = self.offset.min(total.saturating_sub(visible));
    }

    pub(super) fn offset(&self) -> usize {
        self.offset
    }

    pub(super) fn at_oldest(&self, visible: usize, total: usize) -> bool {
        self.offset == total.saturating_sub(visible)
    }
}

fn appended_lines(previous: &[String], current: &[String]) -> usize {
    let overlap = (1..=previous.len().min(current.len()))
        .rev()
        .find(|count| previous[previous.len() - count..] == current[..*count])
        .unwrap_or(0);
    current.len().saturating_sub(overlap)
}

pub(super) fn draw(
    frame: &mut Frame<'_>,
    state: &State,
    selected: usize,
    log: &[String],
    log_offset: usize,
) {
    let [header, table, log_panel, footer] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Fill(2),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    let mut help = "Up/Down Select node   Enter Snoop   q Quit".to_owned();
    if let State::Online { status, nodes, .. } = state {
        if let Some(page) = nodes.iter().find(|node| node.sysop_page.is_some()) {
            help = format!(
                "PAGE: node {} | Select its row and press a to answer",
                page.number
            );
        }
        frame.render_widget(
            Paragraph::new(format!(
                "Imperator {} | up {}s | {}/{} nodes | {}",
                clean(&status.version),
                status.uptime_seconds,
                status.nodes_in_use,
                status.node_capacity,
                clean(&status.listeners.join(" / ")),
            ))
            .block(Block::bordered().title("System")),
            header,
        );
        let rows = nodes.iter().map(|node| {
            Row::new([
                node.number.to_string(),
                clean(node.user.as_deref().unwrap_or("-")),
                clean(node.location.as_deref().unwrap_or("-")),
                if node.sysop_page.is_some() {
                    "Sysop page".into()
                } else {
                    clean(node.activity.as_deref().unwrap_or("-"))
                },
                node.remaining_seconds.map_or_else(
                    || "-".to_owned(),
                    |left| format!("{}:{:02}", left / 60, left % 60),
                ),
                clean(&node.transport),
                clean(&node.peer),
            ])
        });
        frame.render_stateful_widget(
            Table::new(
                rows,
                [
                    Constraint::Length(4),
                    Constraint::Fill(2),
                    Constraint::Fill(2),
                    Constraint::Fill(2),
                    Constraint::Length(6),
                    Constraint::Length(9),
                    Constraint::Fill(3),
                ],
            )
            .header(
                Row::new([
                    "Node",
                    "Caller",
                    "Location",
                    "Activity",
                    "Left",
                    "Transport",
                    "Peer",
                ])
                .style(Style::new().add_modifier(Modifier::BOLD)),
            )
            .block(Block::bordered().title("Nodes"))
            .row_highlight_style(Style::new().add_modifier(Modifier::REVERSED)),
            table,
            &mut TableState::default().with_selected(
                (!nodes.is_empty()).then_some(selected.min(nodes.len().saturating_sub(1))),
            ),
        );
        let shown = usize::from(log_panel.height.saturating_sub(2));
        let top = log.len().saturating_sub(shown).saturating_sub(log_offset);
        let lines: Vec<_> = log
            .iter()
            .skip(top)
            .take(shown)
            .map(|line| clean(line))
            .collect();
        frame.render_widget(
            Paragraph::new(lines.join("\n"))
                .block(Block::bordered().title("System log (PgUp/PgDn, Home/End)")),
            log_panel,
        );
    } else {
        let message = match state {
            State::Connecting => "Connecting to impd...".to_owned(),
            State::Disconnected(error) => format!("Disconnected: {}. Retrying...", clean(error)),
            State::Online { .. } => unreachable!(),
        };
        frame.render_widget(Paragraph::new(message), header);
    }
    frame.render_widget(Paragraph::new(help), footer);
}

pub(super) fn visible_log_lines(height: u16) -> usize {
    let area = ratatui::layout::Rect::new(0, 0, 1, height);
    let [_, _, log_panel, _] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Fill(2),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(area);
    usize::from(log_panel.height.saturating_sub(2))
}

#[cfg(test)]
mod tests {
    use super::*;
    use imp_admin::{AdminListener, SystemLogPage};

    #[test]
    fn pending_page_is_visible_without_opening_snoop() -> Result<()> {
        let state = State::Online {
            status: Status {
                version: "test".into(),
                uptime_seconds: 0,
                node_capacity: 32,
                nodes_in_use: 1,
                listeners: vec![],
            },
            nodes: vec![Node {
                number: 7,
                transport: "Telnet".into(),
                peer: "127.0.0.1:40000".into(),
                connected_seconds: 12,
                user: Some("Caller".into()),
                location: None,
                activity: Some("In chat".into()),
                remaining_seconds: Some(60),
                sysop_page: Some(3),
            }],
            log: vec![],
            log_before: None,
        };
        let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24))?;
        terminal.draw(|frame| draw(frame, &state, 0, &[], 0))?;
        let output: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(ratatui::buffer::Cell::symbol)
            .collect();
        assert!(
            output.contains("PAGE: node 7") && output.contains("press a to answer"),
            "{output}"
        );
        Ok(())
    }

    async fn mock(
        listener: &mut AdminListener,
        uptime: u64,
        log: Option<SystemLogPage>,
    ) -> Result<()> {
        let mut stream = listener.accept().await?;
        for reply in [
            Reply::Status(Status {
                version: "test".into(),
                uptime_seconds: uptime,
                node_capacity: 32,
                nodes_in_use: 0,
                listeners: Vec::new(),
            }),
            Reply::Nodes(Vec::new()),
            Reply::LogPage(log),
        ] {
            let Some(Message::Request(request)) = imp_admin::read_frame(&mut stream).await? else {
                bail!("expected a request");
            };
            imp_admin::write_frame(
                &mut stream,
                &Message::Response(imp_admin::Response {
                    version: PROTOCOL_VERSION,
                    id: request.id,
                    result: Ok(reply),
                }),
            )
            .await?;
        }
        Ok(())
    }

    #[tokio::test]
    async fn no_configured_log_shows_a_notice_without_history_cursor() -> Result<()> {
        let root = tempfile::tempdir()?;
        let endpoint = Endpoint::for_system(root.path(), None)?;
        let mut listener = AdminListener::bind(&endpoint)?;
        let (updates, mut state) = watch::channel(State::Connecting);
        let worker = tokio::spawn(watch(endpoint, updates));
        mock(&mut listener, 1, None).await?;
        state
            .wait_for(|state| {
                matches!(state, State::Online { log, log_before: None, .. }
                    if log == &["No system log is configured."])
            })
            .await?;
        worker.abort();
        Ok(())
    }

    #[test]
    fn log_viewport_stays_at_live_end_until_scrolled() {
        let mut viewport = LogViewport::default();
        let mut log = vec!["one".into(), "two".into()];
        viewport.observe(&log);
        assert_eq!(viewport.offset(), 0);

        log.push("three".into());
        viewport.observe(&log);
        assert_eq!(viewport.offset(), 0);

        viewport.scroll_up(1, log.len());
        assert_eq!(viewport.offset(), 1);
        log.push("four".into());
        viewport.observe(&log);
        assert_eq!(viewport.offset(), 2);

        viewport.live();
        assert_eq!(viewport.offset(), 0);
    }

    #[test]
    fn log_viewport_clamps_navigation_and_resize_boundaries() {
        let mut viewport = LogViewport::default();
        viewport.scroll_up(5, 3);
        assert_eq!(viewport.offset(), 0);

        viewport.oldest(2, 8);
        assert_eq!(viewport.offset(), 6);
        assert!(viewport.at_oldest(2, 8));
        viewport.scroll_up(2, 8);
        assert_eq!(viewport.offset(), 6);
        viewport.scroll_down(2);
        assert_eq!(viewport.offset(), 4);
        viewport.clamp(6, 8);
        assert_eq!(viewport.offset(), 2);
        viewport.scroll_down(10);
        assert_eq!(viewport.offset(), 0);
        assert!(!viewport.at_oldest(2, 8));
    }

    #[tokio::test]
    async fn reconnects_and_replaces_snapshot_when_daemon_restarts() -> Result<()> {
        time::timeout(Duration::from_secs(15), async {
            let root = tempfile::tempdir()?;
            let endpoint = Endpoint::for_system(root.path(), None)?;
            let mut listener = AdminListener::bind(&endpoint)?;
            let (updates, mut state) = watch::channel(State::Connecting);
            let worker = tokio::spawn(watch(endpoint.clone(), updates));
            mock(
                &mut listener,
                99,
                Some(SystemLogPage {
                    lines: vec!["Log line".into()],
                    before: None,
                }),
            )
            .await?;
            state.wait_for(|state| matches!(state, State::Online { status, .. } if status.uptime_seconds == 99)).await?;
            drop(listener);
            state.wait_for(|state| matches!(state, State::Disconnected(_))).await?;
            let mut listener = AdminListener::bind(&endpoint)?;
            mock(
                &mut listener,
                1,
                Some(SystemLogPage {
                    lines: vec!["Log line".into()],
                    before: None,
                }),
            )
            .await?;
            state.wait_for(|state| matches!(state, State::Online { status, .. } if status.uptime_seconds == 1)).await?;
            worker.abort();
            Ok(())
        }).await?
    }
}
