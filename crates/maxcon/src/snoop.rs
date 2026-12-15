use std::{collections::VecDeque, time::Duration};

use anyhow::{Result, bail};
use max_admin::{Command, Endpoint, Event, Message, PROTOCOL_VERSION, Reply, Request, SnoopData};
use max_core::charset::{Charset, ControlMode};
use max_term::{OutputCharset, TerminalEncoder, VideoMode, avatar::AvatarTranslator};
use ratatui::{
    Frame,
    layout::{Constraint, Layout},
    widgets::{Block, Paragraph},
};
use tokio::{sync::mpsc, task::JoinHandle};

use crate::overview::{State, clean};

pub(super) struct View {
    node: u16,
    screen: vt100::Parser,
    avatar: AvatarTranslator,
    keys: VecDeque<String>,
    events: mpsc::Receiver<Result<Event, String>>,
    worker: JoinHandle<()>,
    status: String,
}

impl View {
    pub(super) fn open(endpoint: Endpoint, node: u16) -> Self {
        let (sender, events) = mpsc::channel(64);
        Self {
            node,
            events,
            screen: vt100::Parser::new(25, 80, 0),
            avatar: translator(),
            keys: VecDeque::new(),
            worker: tokio::spawn(async move {
                if let Err(error) = receive(endpoint, node, &sender).await {
                    let _ = sender.send(Err(error.to_string())).await;
                }
            }),
            status: "Waiting for terminal data".into(),
        }
    }

    pub(super) fn update(&mut self) {
        for _ in 0..64 {
            match self.events.try_recv() {
                Ok(Ok(Event::Snoop(SnoopData::Output {
                    bytes,
                    utf8,
                    avatar,
                }))) => {
                    if avatar {
                        self.screen.process(&self.avatar.translate(&bytes));
                    } else if utf8 {
                        self.screen.process(&bytes);
                    } else if let Ok(text) = Charset::Cp437.decode(&bytes, ControlMode::Text) {
                        self.screen.process(text.as_bytes());
                    }
                    if self.status == "Waiting for terminal data" {
                        self.status.clear();
                    }
                }
                Ok(Ok(Event::Snoop(SnoopData::Key { label }))) => {
                    if self.keys.len() == 24 {
                        self.keys.pop_front();
                    }
                    self.keys.push_back(clean(&label));
                }
                Ok(Ok(Event::SnoopLagged { dropped })) => {
                    self.screen = vt100::Parser::new(25, 80, 0);
                    self.avatar = translator();
                    self.status = format!("Dropped {dropped} frame(s); waiting for a fresh screen");
                }
                Ok(Ok(_)) => {}
                Ok(Err(error)) => self.status = clean(&error),
                Err(mpsc::error::TryRecvError::Disconnected) => {
                    if self.status.is_empty() || self.status == "Waiting for terminal data" {
                        self.status = "Snoop ended; press Esc to return".into();
                    }
                    break;
                }
                Err(mpsc::error::TryRecvError::Empty) => break,
            }
        }
    }

    pub(super) fn draw(&self, frame: &mut Frame<'_>, state: &State) {
        let [status, screen, keys, footer] = Layout::vertical([
            Constraint::Length(3),
            Constraint::Fill(1),
            Constraint::Length(2),
            Constraint::Length(1),
        ])
        .areas(frame.area());
        let mut line = format!("Node {}", self.node);
        if let State::Online { nodes, .. } = state
            && let Some(node) = nodes.iter().find(|node| node.number == self.node)
        {
            use std::fmt::Write as _;
            let _ = write!(
                line,
                " | {} | {} | {} | {}s left",
                clean(node.user.as_deref().unwrap_or("-")),
                clean(&node.transport),
                clean(node.activity.as_deref().unwrap_or("-")),
                node.remaining_seconds.unwrap_or_default()
            );
        }
        frame.render_widget(
            Paragraph::new(line).block(Block::bordered().title("Caller status")),
            status,
        );
        frame.render_widget(
            Paragraph::new(self.screen.screen().contents()).block(Block::bordered().title("Snoop")),
            screen,
        );
        frame.render_widget(
            Paragraph::new(format!(
                "Keys: {}\n{}",
                self.keys.iter().cloned().collect::<Vec<_>>().join(" "),
                self.status
            )),
            keys,
        );
        frame.render_widget(Paragraph::new("Esc Overview   q Quit"), footer);
    }
}

impl Drop for View {
    fn drop(&mut self) {
        self.worker.abort();
    }
}

fn translator() -> AvatarTranslator {
    AvatarTranslator::new(TerminalEncoder::new(VideoMode::Ansi, OutputCharset::Utf8))
}

async fn receive(
    endpoint: Endpoint,
    node: u16,
    sender: &mpsc::Sender<Result<Event, String>>,
) -> Result<()> {
    let mut stream = tokio::time::timeout(Duration::from_secs(3), async {
        let mut stream = max_admin::connect(&endpoint).await?;
        max_admin::write_frame(
            &mut stream,
            &Message::Request(Request {
                version: PROTOCOL_VERSION,
                id: 1,
                command: Command::Snoop { node },
            }),
        )
        .await?;
        match max_admin::read_frame(&mut stream).await? {
            Some(Message::Response(response))
                if response.version == PROTOCOL_VERSION && response.id == 1 =>
            {
                match response.result {
                    Ok(Reply::Subscribed) => Ok(stream),
                    Err(error) => bail!("{error}"),
                    Ok(_) => bail!("expected a snoop subscription"),
                }
            }
            _ => bail!("invalid snoop response"),
        }
    })
    .await??;
    while let Some(Message::Event(frame)) = max_admin::read_frame(&mut stream).await? {
        if frame.version != PROTOCOL_VERSION || frame.subscription_id != 1 {
            bail!("invalid snoop event");
        }
        if sender.send(Ok(frame.event)).await.is_err() {
            break;
        }
    }
    Ok(())
}
