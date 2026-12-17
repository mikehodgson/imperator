use std::{collections::VecDeque, time::Duration};

use anyhow::{Result, bail};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use imp_admin::{Command, Endpoint, Event, Message, PROTOCOL_VERSION, Reply, Request, SnoopData};
use imp_core::charset::{Charset, ControlMode};
use imp_term::{OutputCharset, TerminalEncoder, VideoMode, avatar::AvatarTranslator};
use ratatui::{
    Frame,
    layout::{Constraint, Layout},
    widgets::{Block, Paragraph},
};
use tokio::{sync::mpsc, task::JoinHandle};

use crate::operator;
use crate::overview::{State, clean};

enum Notice {
    Attached(u64),
    Event(Event),
}

pub(super) struct View {
    node: u16,
    screen: vt100::Parser,
    avatar: AvatarTranslator,
    keys: VecDeque<String>,
    events: mpsc::Receiver<Result<Notice, String>>,
    worker: JoinHandle<()>,
    status: String,
    session: Option<u64>,
    action: operator::Controls,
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
            session: None,
            action: operator::Controls::default(),
        }
    }

    pub(super) fn update(&mut self) {
        self.action.update();
        for _ in 0..64 {
            match self.events.try_recv() {
                Ok(Ok(Notice::Attached(session))) => self.session = Some(session),
                Ok(Ok(Notice::Event(Event::Snoop(SnoopData::Output {
                    bytes,
                    utf8,
                    avatar,
                })))) => {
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
                Ok(Ok(Notice::Event(Event::Snoop(SnoopData::Key { label })))) => {
                    if self.keys.len() == 24 {
                        self.keys.pop_front();
                    }
                    self.keys.push_back(clean(&label));
                }
                Ok(Ok(Notice::Event(Event::SnoopLagged { dropped }))) => {
                    self.screen = vt100::Parser::new(25, 80, 0);
                    self.avatar = translator();
                    self.status = format!("Dropped {dropped} frame(s); waiting for a fresh screen");
                }
                Ok(Ok(_)) => {}
                Ok(Err(error)) => self.status = clean(&error),
                Err(mpsc::error::TryRecvError::Disconnected) => {
                    self.session = None;
                    if self.status.is_empty() || self.status == "Waiting for terminal data" {
                        self.status = "Snoop ended; press Esc to return".into();
                    }
                    break;
                }
                Err(mpsc::error::TryRecvError::Empty) => break,
            }
        }
    }

    pub(super) fn key(&mut self, key: KeyEvent, endpoint: &Endpoint) -> bool {
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            return false;
        }
        self.action.key(key, endpoint, self.node, self.session)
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
        if !self.action.draw_chat(frame, screen) {
            frame.render_widget(
                Paragraph::new(self.screen.screen().contents())
                    .block(Block::bordered().title("Snoop")),
                screen,
            );
        }
        frame.render_widget(
            Paragraph::new(format!(
                "Keys: {}\n{}",
                self.keys.iter().cloned().collect::<Vec<_>>().join(" "),
                self.action.message().unwrap_or(&self.status)
            )),
            keys,
        );
        frame.render_widget(
            Paragraph::new(
                "Esc Back   Alt-C Chat   Up/Down Time   p Privilege   k Kick   l Lock out",
            ),
            footer,
        );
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
    sender: &mpsc::Sender<Result<Notice, String>>,
) -> Result<()> {
    let (mut stream, session) = tokio::time::timeout(Duration::from_secs(3), async {
        let mut stream = imp_admin::connect(&endpoint).await?;
        imp_admin::write_frame(
            &mut stream,
            &Message::Request(Request {
                version: PROTOCOL_VERSION,
                id: 1,
                command: Command::Snoop { node },
            }),
        )
        .await?;
        match imp_admin::read_frame(&mut stream).await? {
            Some(Message::Response(response))
                if response.version == PROTOCOL_VERSION && response.id == 1 =>
            {
                match response.result {
                    Ok(Reply::Snooping { session }) => Ok((stream, session)),
                    Err(error) => bail!("{error}"),
                    Ok(_) => bail!("expected a snoop subscription"),
                }
            }
            _ => bail!("invalid snoop response"),
        }
    })
    .await??;
    if sender.send(Ok(Notice::Attached(session))).await.is_err() {
        return Ok(());
    }
    while let Some(Message::Event(frame)) = imp_admin::read_frame(&mut stream).await? {
        if frame.version != PROTOCOL_VERSION || frame.subscription_id != 1 {
            bail!("invalid snoop event");
        }
        if sender.send(Ok(Notice::Event(frame.event))).await.is_err() {
            break;
        }
    }
    Ok(())
}
