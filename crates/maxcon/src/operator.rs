use std::{collections::VecDeque, time::Duration};

use anyhow::{Result, anyhow, bail};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use max_admin::{Command, Endpoint, Event, Message, NodeAction, PROTOCOL_VERSION, Reply, Request};
use ratatui::{
    Frame,
    layout::Rect,
    widgets::{Block, Paragraph},
};
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinHandle,
    time,
};

use crate::overview::{Client, clean};

#[derive(Default)]
pub(super) struct Controls {
    entry: Option<Entry>,
    reply: Option<oneshot::Receiver<Result<String>>>,
    status: Option<String>,
    chat: Option<Chat>,
}

enum Entry {
    Privilege(String),
    Confirm(NodeAction),
}

impl Controls {
    pub(super) fn update(&mut self) {
        if let Some(reply) = &mut self.reply {
            match reply.try_recv() {
                Ok(result) => {
                    self.status = Some(clean(&result.unwrap_or_else(|error| error.to_string())));
                    self.reply = None;
                }
                Err(oneshot::error::TryRecvError::Closed) => {
                    self.status = Some("Operator request ended without a response".into());
                    self.reply = None;
                }
                Err(oneshot::error::TryRecvError::Empty) => {}
            }
        }
        if let Some(chat) = &mut self.chat {
            chat.update();
        }
    }

    pub(super) fn message(&self) -> Option<&str> {
        self.status.as_deref()
    }

    pub(super) fn key(
        &mut self,
        key: KeyEvent,
        endpoint: &Endpoint,
        node: u16,
        session: Option<u64>,
    ) -> bool {
        if self.chat_key(key) {
            return true;
        }
        let Some(session) = session else { return false };
        let action = if let Some(entry) = &mut self.entry {
            let action = match (entry, key.code) {
                (Entry::Confirm(action), KeyCode::Char('y' | 'Y')) => Some(action.clone()),
                (_, KeyCode::Esc) | (Entry::Confirm(_), _) => None,
                (Entry::Privilege(input), KeyCode::Enter) => {
                    if let Ok(level) = if input.is_empty() {
                        Ok(None)
                    } else {
                        input.parse().map(Some)
                    } {
                        Some(NodeAction::Privilege { level })
                    } else {
                        self.entry = None;
                        self.status = Some("Privilege must be 0 through 65535".into());
                        return true;
                    }
                }
                (Entry::Privilege(input), KeyCode::Char(ch))
                    if ch.is_ascii_digit() && input.len() < 5 =>
                {
                    input.push(ch);
                    self.status = Some(format!("Temporary privilege (blank restores): {input}"));
                    return true;
                }
                (Entry::Privilege(input), KeyCode::Backspace) => {
                    input.pop();
                    self.status = Some(format!("Temporary privilege (blank restores): {input}"));
                    return true;
                }
                _ => return true,
            };
            self.entry = None;
            self.status = None;
            let Some(action) = action else { return true };
            action
        } else {
            match key.code {
                KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::ALT) => {
                    self.chat = Some(Chat::open(
                        endpoint.clone(),
                        Command::OperatorChat { node, session },
                    ));
                    return true;
                }
                KeyCode::Up => NodeAction::Time { minutes: 1 },
                KeyCode::Down => NodeAction::Time { minutes: -1 },
                KeyCode::Char('p') => {
                    self.entry = Some(Entry::Privilege(String::new()));
                    self.status = Some("Temporary privilege (blank restores): ".into());
                    return true;
                }
                KeyCode::Char('k' | 'l') => {
                    let kick = key.code == KeyCode::Char('k');
                    self.entry = Some(Entry::Confirm(if kick {
                        NodeAction::Kick
                    } else {
                        NodeAction::Lockout
                    }));
                    self.status = Some(
                        if kick {
                            "Kick this caller? [y/N]"
                        } else {
                            "Disable this account and disconnect? [y/N]"
                        }
                        .into(),
                    );
                    return true;
                }
                _ => return false,
            }
        };
        self.request(endpoint.clone(), node, session, action);
        true
    }

    pub(super) fn answer_page(&mut self, endpoint: Endpoint, node: u16, page: u64) {
        self.chat = Some(Chat::open(endpoint, Command::AcceptPage { node, page }));
    }

    pub(super) fn chat_key(&mut self, key: KeyEvent) -> bool {
        let Some(chat) = &mut self.chat else {
            return false;
        };
        if key.code == KeyCode::Esc {
            self.chat = None;
        } else {
            chat.key(key);
        }
        true
    }

    fn request(&mut self, endpoint: Endpoint, node: u16, session: u64, action: NodeAction) {
        if self.reply.is_none() {
            let (send, receive) = oneshot::channel();
            self.reply = Some(receive);
            self.status = Some("Waiting for caller prompt...".into());
            tokio::spawn(async move {
                let result = async {
                    let mut client = Client::connect(&endpoint).await?;
                    let reply = time::timeout(
                        Duration::from_secs(10),
                        client.request(Command::Operate {
                            node,
                            session,
                            action,
                        }),
                    )
                    .await??
                    .map_err(|error| anyhow!(error))?;
                    match reply {
                        Reply::Accepted { message } => Ok(message),
                        _ => bail!("unexpected operator response"),
                    }
                }
                .await;
                let _ = send.send(result);
            });
        }
    }

    pub(super) fn draw_chat(&self, frame: &mut Frame<'_>, area: Rect) -> bool {
        let Some(chat) = &self.chat else { return false };
        chat.draw(frame, area);
        true
    }
}

struct Chat {
    messages: VecDeque<String>,
    input: String,
    outgoing: mpsc::Sender<String>,
    incoming: mpsc::Receiver<String>,
    worker: JoinHandle<()>,
}

impl Chat {
    fn open(endpoint: Endpoint, command: Command) -> Self {
        let (outgoing, mut send_lines) = mpsc::channel(16);
        let (receive_lines, incoming) = mpsc::channel(16);
        let worker = tokio::spawn(async move {
            let message = match talk(&endpoint, command, &mut send_lines, &receive_lines).await {
                Ok(()) => "Chat ended.".to_owned(),
                Err(error) => format!("Chat ended: {error}"),
            };
            let _ = receive_lines.send(message).await;
        });
        Self {
            messages: VecDeque::from(["Waiting for caller prompt...".into()]),
            input: String::new(),
            outgoing,
            incoming,
            worker,
        }
    }

    fn update(&mut self) {
        while let Ok(line) = self.incoming.try_recv() {
            self.push(clean(&line));
        }
    }

    fn key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char(ch) if !ch.is_control() && self.input.chars().count() < 256 => {
                self.input.push(ch);
            }
            KeyCode::Backspace => {
                self.input.pop();
            }
            KeyCode::Enter if !self.input.trim().is_empty() => {
                match self.outgoing.try_send(self.input.clone()) {
                    Ok(()) => {
                        let text = std::mem::take(&mut self.input);
                        self.push(format!("You: {text}"));
                    }
                    Err(error) => self.push(error.to_string()),
                }
            }
            _ => {}
        }
    }

    fn push(&mut self, line: String) {
        if self.messages.len() == 100 {
            self.messages.pop_front();
        }
        self.messages.push_back(line);
    }

    fn draw(&self, frame: &mut Frame<'_>, area: Rect) {
        let count = usize::from(area.height.saturating_sub(3));
        let mut lines: Vec<_> = self
            .messages
            .iter()
            .skip(self.messages.len().saturating_sub(count))
            .cloned()
            .collect();
        lines.push(format!("> {}", self.input));
        frame.render_widget(
            Paragraph::new(lines.join("\n"))
                .block(Block::bordered().title("Operator chat - Esc ends")),
            area,
        );
    }
}

impl Drop for Chat {
    fn drop(&mut self) {
        self.worker.abort();
    }
}

async fn talk(
    endpoint: &Endpoint,
    command: Command,
    outgoing: &mut mpsc::Receiver<String>,
    incoming: &mpsc::Sender<String>,
) -> Result<()> {
    let mut client = Client::connect(endpoint).await?;
    let reply = time::timeout(Duration::from_secs(10), client.request(command))
        .await??
        .map_err(|error| anyhow!(error))?;
    if reply != Reply::Subscribed {
        bail!("unexpected chat response");
    }
    if incoming.send("Chat connected.".into()).await.is_err() {
        return Ok(());
    }
    let (mut reader, mut writer) = tokio::io::split(client.stream);
    let mut id = 1;
    loop {
        let read = max_admin::read_frame(&mut reader);
        tokio::pin!(read);
        let message = loop {
            tokio::select! {
                result = &mut read => break result?,
                text = outgoing.recv() => {
                    let Some(text) = text else { return Ok(()) };
                    id += 1;
                    max_admin::write_frame(&mut writer, &Message::Request(Request {
                        version: PROTOCOL_VERSION, id, command: Command::ChatLine { text },
                    })).await?;
                }
            }
        };
        let line = match message {
            Some(Message::Event(frame))
                if frame.version == PROTOCOL_VERSION && frame.subscription_id == 1 =>
            {
                let Event::OperatorLine { text } = frame.event else {
                    bail!("unexpected chat event");
                };
                format!("Caller: {text}")
            }
            Some(Message::Response(reply)) if reply.version == PROTOCOL_VERSION => {
                if let Err(error) = reply.result {
                    error
                } else {
                    continue;
                }
            }
            None => return Ok(()),
            _ => bail!("invalid chat response"),
        };
        if incoming.send(line).await.is_err() {
            return Ok(());
        }
    }
}
