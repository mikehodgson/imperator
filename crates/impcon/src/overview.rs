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
    let log = match client.request(Command::LogTail).await? {
        Ok(Reply::LogTail(Some(lines))) => lines,
        Ok(Reply::LogTail(None)) => vec!["No system log is configured.".to_owned()],
        Ok(_) => bail!("expected a system log tail"),
        Err(error) => vec![error],
    };
    Ok(State::Online { status, nodes, log })
}

pub(super) fn clean(value: &str) -> String {
    value.chars().filter(|ch| !ch.is_control()).collect()
}

pub(super) fn draw(frame: &mut Frame<'_>, state: &State, selected: usize) {
    let [header, table, log_panel, footer] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Fill(2),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    let mut help = "Up/Down Select node   Enter Snoop   q Quit".to_owned();
    if let State::Online { status, nodes, log } = state {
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
        let recent: Vec<_> = log[log.len().saturating_sub(shown)..]
            .iter()
            .map(|line| clean(line))
            .collect();
        frame.render_widget(
            Paragraph::new(recent.join("\n")).block(Block::bordered().title("System log")),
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

#[cfg(test)]
mod tests {
    use super::*;
    use imp_admin::AdminListener;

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
        };
        let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24))?;
        terminal.draw(|frame| draw(frame, &state, 0))?;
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

    async fn mock(listener: &mut AdminListener, uptime: u64) -> Result<()> {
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
            Reply::LogTail(Some(vec!["Log line".into()])),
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
    async fn reconnects_and_replaces_snapshot_when_daemon_restarts() -> Result<()> {
        time::timeout(Duration::from_secs(15), async {
            let root = tempfile::tempdir()?;
            let endpoint = Endpoint::for_system(root.path(), None)?;
            let mut listener = AdminListener::bind(&endpoint)?;
            let (updates, mut state) = watch::channel(State::Connecting);
            let worker = tokio::spawn(watch(endpoint.clone(), updates));
            mock(&mut listener, 99).await?;
            state.wait_for(|state| matches!(state, State::Online { status, .. } if status.uptime_seconds == 99)).await?;
            drop(listener);
            state.wait_for(|state| matches!(state, State::Disconnected(_))).await?;
            let mut listener = AdminListener::bind(&endpoint)?;
            mock(&mut listener, 1).await?;
            state.wait_for(|state| matches!(state, State::Online { status, .. } if status.uptime_seconds == 1)).await?;
            worker.abort();
            Ok(())
        }).await?
    }
}
