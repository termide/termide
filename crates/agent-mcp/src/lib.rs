//! MCP client of the termide coding agent: tools from servers over stdio or
//! over Streamable HTTP; and the server that serves termide's own tools to an
//! external agent.
//!
//! Servers are connected in the background when a panel opens, one thread
//! each, because an `npx` server can take seconds to come up and the UI
//! must not wait for it. Their tools reach the agent as [`LateTools`] through
//! a subscription: whoever subscribes gets what has connected so far at once
//! and the rest as it arrives. One connection per server is shared by every
//! panel-side consumer; requests on it are serialised.
//!
//! The set is not fixed once connected: a server that announces a change of
//! tools is listed again, a reload of the configuration connects what changed
//! and lets go of what left, and `/mcp login` signs in to a server that asks
//! for OAuth. Each of these reaches the subscribers as one more
//! [`LateTools`] for the server, replacing what it said before.

mod client;
mod http;
mod oauth;
pub mod process;
mod server;
mod tool;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use termide_agent_core::{
    LateTools, McpReload, McpServerConfig, McpServerState, McpSignIn, McpStatus, McpTarget, Tool,
};

pub use client::{McpClient, McpToolInfo, McpTransport, OnMessage, PROTOCOL_VERSION};
pub use http::HttpClient;
pub use oauth::{Grant, TokenStore};
pub use server::{CallIds, Finished, McpServer, RunningCall, SERVER_NAME};
pub use tool::{tool_name, McpTool};

/// Above this many tools from one server without a `tools` filter, the
/// panel is told: every schema goes into every request.
pub const MANY_TOOLS: usize = 20;

/// The notification a server sends when its tools change.
const TOOLS_CHANGED: &str = "notifications/tools/list_changed";

enum State {
    Pending,
    Ready(Vec<Arc<dyn Tool>>),
    Failed(String),
    NeedsLogin,
    SigningIn,
    /// From a project, not approved: listed, never started.
    Withheld,
}

/// One configured server and where its connection stands.
struct Entry {
    config: McpServerConfig,
    state: State,
    /// Bumped at every connection attempt: what a thread brings back for an
    /// older one — a server reloaded meanwhile — is dropped, not shown.
    generation: u64,
    /// The live connection, kept to list the tools again when they change.
    client: Option<Arc<dyn McpTransport>>,
    /// Bumped at every new listing; only the newest one is applied, so two
    /// changes in a row cannot land in the wrong order.
    listing: u64,
    /// The server said its tools changed before its connection was stored
    /// here: they are listed again once it is.
    relist_owed: bool,
    /// Set to give up a sign-in waiting in the browser.
    login_cancel: Option<Arc<AtomicBool>>,
}

/// Where a server stands before its first attempt: held back, or about to
/// connect.
fn idle_state(config: &McpServerConfig) -> State {
    if config.withheld {
        State::Withheld
    } else {
        State::Pending
    }
}

impl Entry {
    fn new(config: McpServerConfig) -> Self {
        Self {
            state: idle_state(&config),
            config,
            generation: 0,
            client: None,
            listing: 0,
            relist_owed: false,
            login_cancel: None,
        }
    }

    /// A connection that was made and whose server has since gone.
    fn stopped(&self) -> bool {
        matches!(self.state, State::Ready(_))
            && self.client.as_ref().is_some_and(|client| client.stopped())
    }

    fn cancel_login(&mut self) {
        if let Some(cancel) = self.login_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}

type Opener = Box<dyn Fn(&str) + Send + Sync>;

/// The configured servers of one panel and their connections.
pub struct Connections {
    entries: Mutex<BTreeMap<String, Entry>>,
    subscribers: Mutex<Vec<Sender<LateTools>>>,
    started: AtomicBool,
    /// Where OAuth sign-ins are kept; without it a server that asks for one
    /// is reported as refusing us.
    tokens: Option<Arc<TokenStore>>,
    /// Opens the browser on a sign-in's address.
    opener: Opener,
    /// The handlers a connection calls hold this, not the connections: a
    /// connection is owned here, and must not own its owner back.
    me: Weak<Connections>,
}

impl Connections {
    /// The servers, with no OAuth sign-in.
    #[must_use]
    pub fn new(servers: BTreeMap<String, McpServerConfig>) -> Arc<Self> {
        Self::build(servers, None, Box::new(|_| {}))
    }

    /// The servers, with the sign-ins kept in `tokens`; `/mcp login` opens
    /// the system browser.
    #[must_use]
    pub fn with_tokens(
        servers: BTreeMap<String, McpServerConfig>,
        tokens: TokenStore,
    ) -> Arc<Self> {
        Self::with_opener(servers, tokens, |url| {
            if let Err(error) = open::that_detached(url) {
                log::warn!("cannot open the browser: {error}");
            }
        })
    }

    /// As [`Connections::with_tokens`], with `opener` in place of the browser.
    #[must_use]
    pub fn with_opener(
        servers: BTreeMap<String, McpServerConfig>,
        tokens: TokenStore,
        opener: impl Fn(&str) + Send + Sync + 'static,
    ) -> Arc<Self> {
        Self::build(servers, Some(Arc::new(tokens)), Box::new(opener))
    }

    fn build(
        servers: BTreeMap<String, McpServerConfig>,
        tokens: Option<Arc<TokenStore>>,
        opener: Opener,
    ) -> Arc<Self> {
        let entries = servers
            .into_iter()
            .map(|(name, config)| (name, Entry::new(config)))
            .collect();
        Arc::new_cyclic(|me| Self {
            entries: Mutex::new(entries),
            subscribers: Mutex::new(Vec::new()),
            started: AtomicBool::new(false),
            tokens,
            opener,
            me: me.clone(),
        })
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Entry>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Start connecting (the first time) and receive every server's tools:
    /// those already connected immediately, the others when they are, and
    /// every change after.
    pub fn subscribe(&self) -> Receiver<LateTools> {
        let (tx, rx) = mpsc::channel();
        self.subscribe_into(tx);
        rx
    }

    /// As [`Self::subscribe`], onto a channel the caller made, so that other
    /// sources of tools can share it.
    pub fn subscribe_into(&self, tx: Sender<LateTools>) {
        if !self.started.swap(true, Ordering::Relaxed) {
            let mut entries = self.lock();
            for (name, entry) in entries.iter_mut() {
                self.spawn_connect(name, entry);
            }
        }
        {
            let entries = self.lock();
            for (name, entry) in entries.iter() {
                let source = name.clone();
                let event = match &entry.state {
                    State::Pending | State::SigningIn => continue,
                    State::Ready(tools) => LateTools::Ready {
                        source,
                        tools: tools.clone(),
                    },
                    State::Failed(error) => LateTools::Failed {
                        source,
                        error: error.clone(),
                    },
                    State::NeedsLogin => LateTools::NeedsLogin { source },
                    State::Withheld => LateTools::NeedsApproval {
                        source,
                        launch: entry.config.launch_line(),
                        fingerprint: entry.config.fingerprint(),
                    },
                };
                let _ = tx.send(event);
            }
        }
        self.subscribers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(tx);
    }

    /// The tools of every server connected right now, by server name; a
    /// server still connecting, failed or waiting for a sign-in has none.
    /// Starts no connection: a subscriber did that.
    #[must_use]
    pub fn ready_tools(&self) -> Vec<Arc<dyn Tool>> {
        self.lock()
            .values()
            .filter_map(|entry| match &entry.state {
                State::Ready(tools) => Some(tools.clone()),
                _ => None,
            })
            .flatten()
            .collect()
    }

    fn broadcast(&self, event: &LateTools) {
        self.subscribers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|tx| tx.send(event.clone()).is_ok());
    }

    /// A new attempt at `entry`'s connection, on a thread of its own; the
    /// one before it, if any, is let go.
    fn spawn_connect(&self, name: &str, entry: &mut Entry) {
        entry.generation += 1;
        entry.client = None;
        entry.relist_owed = false;
        if entry.config.withheld {
            entry.state = State::Withheld;
            self.broadcast(&LateTools::NeedsApproval {
                source: name.to_string(),
                launch: entry.config.launch_line(),
                fingerprint: entry.config.fingerprint(),
            });
            return;
        }
        entry.state = State::Pending;
        let generation = entry.generation;
        let config = entry.config.clone();
        // Held to the end of the attempt, so its outcome reaches whoever
        // subscribed even when the owner lets go meanwhile.
        let Some(this) = self.me.upgrade() else {
            return;
        };
        let name = name.to_string();
        let spawned = std::thread::Builder::new()
            .name(format!("termide-mcp-{name}"))
            .spawn(move || this.connect(&name, &config, generation));
        if let Err(error) = spawned {
            entry.state = State::Failed(format!("cannot start a thread: {error}"));
        }
    }

    fn connect(&self, name: &str, config: &McpServerConfig, generation: u64) {
        let outcome = open(
            name,
            config,
            self.tokens.clone(),
            self.on_message(name, generation),
        );
        let mut relist = false;
        let event = {
            let mut entries = self.lock();
            let Some(entry) = entries.get_mut(name).filter(|e| e.generation == generation) else {
                return;
            };
            let source = name.to_string();
            match outcome {
                Ok((client, tools)) => {
                    entry.client = Some(client);
                    entry.state = State::Ready(tools.clone());
                    relist = std::mem::take(&mut entry.relist_owed);
                    LateTools::Ready { source, tools }
                }
                Err(Refusal::NeedsLogin) => {
                    entry.state = State::NeedsLogin;
                    LateTools::NeedsLogin { source }
                }
                Err(Refusal::Failed(error)) => {
                    entry.state = State::Failed(error.clone());
                    LateTools::Failed { source, error }
                }
            }
        };
        self.broadcast(&event);
        if relist {
            self.relist(name, generation);
        }
    }

    /// What a connection calls with a server's notifications: a change of
    /// tools lists them again, off the reader's thread.
    fn on_message(&self, name: &str, generation: u64) -> OnMessage {
        let me = self.me.clone();
        let name = name.to_string();
        Arc::new(move |method, _params| {
            if method != TOOLS_CHANGED {
                return;
            }
            let me = me.clone();
            let name = name.clone();
            let _ = std::thread::Builder::new()
                .name(format!("termide-mcp-{name}-list"))
                .spawn(move || {
                    if let Some(this) = me.upgrade() {
                        this.relist(&name, generation);
                    }
                });
        })
    }

    /// List `name`'s tools again and hand the new set to every subscriber.
    /// A listing that fails keeps the set there was.
    fn relist(&self, name: &str, generation: u64) {
        let (client, config, ticket) = {
            let mut entries = self.lock();
            let Some(entry) = entries.get_mut(name).filter(|e| e.generation == generation) else {
                return;
            };
            let Some(client) = entry.client.clone() else {
                // Still being connected: the change is not lost but owed.
                entry.relist_owed = true;
                return;
            };
            entry.listing += 1;
            (client, entry.config.clone(), entry.listing)
        };
        let tools = match wrap_tools(name, &config, &client) {
            Ok(tools) => tools,
            Err(error) => {
                log::warn!("mcp {name}: the tools changed, but cannot be listed: {error}");
                return;
            }
        };
        {
            let mut entries = self.lock();
            let Some(entry) = entries
                .get_mut(name)
                .filter(|e| e.generation == generation && e.listing == ticket)
            else {
                return;
            };
            entry.state = State::Ready(tools.clone());
        }
        log::info!("mcp {name}: the tools changed, {} now", tools.len());
        self.broadcast(&LateTools::Ready {
            source: name.to_string(),
            tools,
        });
    }

    /// Where every configured server stands, by name.
    #[must_use]
    pub fn status(&self) -> Vec<McpServerState> {
        let entries: Vec<(String, McpStatus, McpServerConfig)> = self
            .lock()
            .iter()
            .map(|(name, entry)| {
                let status = match &entry.state {
                    _ if entry.stopped() => McpStatus::Failed(client::STOPPED.to_string()),
                    State::Pending => McpStatus::Connecting,
                    State::Ready(tools) => McpStatus::Ready { tools: tools.len() },
                    State::Failed(error) => McpStatus::Failed(error.clone()),
                    State::NeedsLogin => McpStatus::NeedsLogin,
                    State::SigningIn => McpStatus::SigningIn,
                    State::Withheld => McpStatus::NeedsApproval,
                };
                (name.clone(), status, entry.config.clone())
            })
            .collect();
        // The grants file is read outside the lock: it is a file, and the
        // connections must not wait on it.
        entries
            .into_iter()
            .map(|(name, status, config)| McpServerState {
                sign_in: self.sign_in_state(&config),
                launch: config.launch_line(),
                fingerprint: config.fingerprint(),
                name,
                status,
            })
            .collect()
    }

    fn sign_in_state(&self, config: &McpServerConfig) -> McpSignIn {
        let (Some(tokens), Ok(McpTarget::Http { url })) = (&self.tokens, config.target()) else {
            return McpSignIn::None;
        };
        let static_key = config
            .headers
            .keys()
            .any(|key| key.trim().eq_ignore_ascii_case("authorization"));
        if static_key {
            McpSignIn::None
        } else if tokens.get(url).is_some() {
            McpSignIn::SignedIn
        } else {
            McpSignIn::SignedOut
        }
    }

    /// Connect `name` again with its configuration from `servers`, whether
    /// or not it changed — or let it go, when it is no longer there. The
    /// other servers are left as they are.
    ///
    /// # Errors
    ///
    /// When no server of that name is configured or connected.
    pub fn reconnect(
        &self,
        name: &str,
        servers: &BTreeMap<String, McpServerConfig>,
    ) -> Result<McpReload, String> {
        let mut report = McpReload::default();
        {
            let mut entries = self.lock();
            match servers.get(name) {
                Some(config) => {
                    let entry = entries
                        .entry(name.to_string())
                        .or_insert_with(|| Entry::new(config.clone()));
                    entry.cancel_login();
                    entry.config = config.clone();
                    if self.started.load(Ordering::Relaxed) {
                        self.spawn_connect(name, entry);
                    } else {
                        entry.state = idle_state(&entry.config);
                    }
                    report.started.push(name.to_string());
                }
                None => {
                    let mut entry = entries
                        .remove(name)
                        .ok_or_else(|| format!("no MCP server named {name}"))?;
                    entry.cancel_login();
                    report.removed.push(name.to_string());
                }
            }
        }
        if !report.removed.is_empty() {
            self.broadcast(&LateTools::Gone {
                source: name.to_string(),
            });
        }
        Ok(report)
    }

    /// Take `servers` as the configuration from now on: a server no longer in
    /// it goes with its tools, a new or changed one connects, one that was not
    /// connected tries again, and a connected one left as it was stays.
    pub fn reload(&self, servers: BTreeMap<String, McpServerConfig>) -> McpReload {
        let mut report = McpReload::default();
        let started = self.started.load(Ordering::Relaxed);
        {
            let mut entries = self.lock();
            entries.retain(|name, entry| {
                if servers.contains_key(name) {
                    return true;
                }
                entry.cancel_login();
                report.removed.push(name.clone());
                false
            });
            for (name, config) in servers {
                let entry = entries
                    .entry(name.clone())
                    .or_insert_with(|| Entry::new(config.clone()));
                let unchanged = entry.config == config;
                if unchanged
                    && matches!(entry.state, State::Ready(_) | State::SigningIn)
                    && !entry.stopped()
                {
                    report.kept.push(name);
                    continue;
                }
                entry.cancel_login();
                entry.config = config;
                if started {
                    self.spawn_connect(&name, entry);
                } else {
                    entry.state = idle_state(&entry.config);
                }
                report.started.push(name);
            }
        }
        for source in &report.removed {
            self.broadcast(&LateTools::Gone {
                source: source.clone(),
            });
        }
        report
    }

    /// Sign in to `name` in the browser, then connect it with the sign-in.
    /// Returns at once; the outcome arrives to the subscribers.
    ///
    /// # Errors
    ///
    /// When there is no such server, it is not a `url` one, sign-ins are not
    /// kept here, or one is already under way.
    pub fn login(&self, name: &str) -> Result<(), String> {
        let tokens = self
            .tokens
            .clone()
            .ok_or("sign-ins are not kept in this session")?;
        let (config, generation, cancel) = {
            let mut entries = self.lock();
            let entry = entries
                .get_mut(name)
                .ok_or_else(|| format!("no MCP server named {name}"))?;
            if !matches!(entry.config.target(), Ok(McpTarget::Http { .. })) {
                return Err(format!("{name} is not a url server"));
            }
            if entry.config.withheld {
                return Err(format!("{name} comes from the project: approve it first"));
            }
            if matches!(entry.state, State::SigningIn) {
                return Err(format!("a sign-in to {name} is already waiting"));
            }
            let cancel = Arc::new(AtomicBool::new(false));
            entry.login_cancel = Some(Arc::clone(&cancel));
            entry.generation += 1;
            entry.state = State::SigningIn;
            entry.client = None;
            (entry.config.clone(), entry.generation, cancel)
        };
        let this = self.me.upgrade().ok_or("the connections are closing")?;
        let name = name.to_string();
        std::thread::Builder::new()
            .name(format!("termide-mcp-{name}-login"))
            .spawn(move || this.sign_in(&name, &config, generation, &tokens, &cancel))
            .map(|_| ())
            .map_err(|error| format!("cannot start a thread: {error}"))
    }

    fn sign_in(
        &self,
        name: &str,
        config: &McpServerConfig,
        generation: u64,
        tokens: &TokenStore,
        cancel: &AtomicBool,
    ) {
        let url = config.url.clone().unwrap_or_default();
        let timeout = Duration::from_secs(config.timeout_secs);
        let agent = termide_http::agent_builder()
            .timeout_connect(timeout)
            .timeout_read(timeout)
            .user_agent(concat!("termide-agent/", env!("CARGO_PKG_VERSION")))
            .build();
        let on_url = |address: &str| {
            self.broadcast(&LateTools::LoginStarted {
                source: name.to_string(),
                url: address.to_string(),
            });
            (self.opener)(address);
        };
        let outcome = oauth::login(&oauth::Login {
            url: &url,
            oauth: &config.oauth,
            agent: &agent,
            on_url: &on_url,
            cancel,
        })
        .and_then(|grant| tokens.put(&url, &grant));
        let mut entries = self.lock();
        let Some(entry) = entries.get_mut(name).filter(|e| e.generation == generation) else {
            return;
        };
        entry.login_cancel = None;
        match outcome {
            Ok(()) => self.spawn_connect(name, entry),
            Err(error) => {
                let error = format!("sign-in failed: {error}");
                entry.state = State::Failed(error.clone());
                drop(entries);
                self.broadcast(&LateTools::Failed {
                    source: name.to_string(),
                    error,
                });
            }
        }
    }

    /// Forget the sign-in kept for `name` and connect it again without one;
    /// `false` when none was kept.
    ///
    /// # Errors
    ///
    /// When there is no such server, it is not a `url` one, or the file of
    /// sign-ins cannot be written.
    pub fn logout(&self, name: &str) -> Result<bool, String> {
        let tokens = self
            .tokens
            .clone()
            .ok_or("sign-ins are not kept in this session")?;
        let mut entries = self.lock();
        let entry = entries
            .get_mut(name)
            .ok_or_else(|| format!("no MCP server named {name}"))?;
        let Ok(McpTarget::Http { url }) = entry.config.target() else {
            return Err(format!("{name} is not a url server"));
        };
        let url = url.to_string();
        entry.cancel_login();
        let removed = tokens.remove(&url)?;
        if self.started.load(Ordering::Relaxed) {
            self.spawn_connect(name, entry);
        }
        Ok(removed)
    }
}

/// Why a server is not connected.
enum Refusal {
    NeedsLogin,
    Failed(String),
}

type Opened = (Arc<dyn McpTransport>, Vec<Arc<dyn Tool>>);

/// Start `config` over the transport it names, shake hands, start listening
/// and wrap its tools.
fn open(
    name: &str,
    config: &McpServerConfig,
    tokens: Option<Arc<TokenStore>>,
    on_message: OnMessage,
) -> Result<Opened, Refusal> {
    let client: Arc<dyn McpTransport> = match config.target().map_err(Refusal::Failed)? {
        McpTarget::Stdio { .. } => {
            let client = Arc::new(McpClient::spawn(name, config).map_err(Refusal::Failed)?);
            client.initialize().map_err(Refusal::Failed)?;
            client
        }
        McpTarget::Http { .. } => {
            let client =
                Arc::new(HttpClient::with_tokens(name, config, tokens).map_err(Refusal::Failed)?);
            if let Err(error) = client.initialize() {
                return Err(if client.needs_login() {
                    Refusal::NeedsLogin
                } else {
                    Refusal::Failed(error)
                });
            }
            client
        }
    };
    client.listen(on_message);
    let tools = wrap_tools(name, config, &client).map_err(Refusal::Failed)?;
    Ok((client, tools))
}

/// The server's tools as the agent's, honouring the `tools` filter (unknown
/// names are reported).
fn wrap_tools(
    name: &str,
    config: &McpServerConfig,
    client: &Arc<dyn McpTransport>,
) -> Result<Vec<Arc<dyn Tool>>, String> {
    let mut infos = client.list_tools()?;
    if let Some(wanted) = &config.tools {
        for missing in wanted
            .iter()
            .filter(|w| !infos.iter().any(|t| &t.name == *w))
        {
            log::warn!("mcp {name}: no tool named {missing}");
        }
        infos.retain(|info| wanted.contains(&info.name));
    } else if infos.len() > MANY_TOOLS {
        log::warn!(
            "mcp {name}: {} tools, each sent with every request; consider tools = [...] in mcp.toml",
            infos.len()
        );
    }
    Ok(infos
        .into_iter()
        .map(|info| Arc::new(McpTool::new(name, info, Arc::clone(client))) as Arc<dyn Tool>)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn subscribers_learn_of_failures_and_late_ones_get_the_replay() {
        let mut servers = BTreeMap::new();
        servers.insert(
            "ghost".to_string(),
            McpServerConfig {
                command: Some("/nonexistent/termide-mcp-test-server".into()),
                timeout_secs: 2,
                ..Default::default()
            },
        );
        let connections = Connections::new(servers);
        assert!(!connections.is_empty());
        let first = connections.subscribe();
        let event = first.recv_timeout(Duration::from_secs(5)).unwrap();
        let LateTools::Failed { source, error } = event else {
            panic!("expected a failure");
        };
        assert_eq!(source, "ghost");
        assert!(error.contains("cannot start"), "{error}");

        // A subscriber arriving after the fact gets the same word at once.
        let late = connections.subscribe();
        assert!(matches!(
            late.recv_timeout(Duration::from_secs(1)).unwrap(),
            LateTools::Failed { .. }
        ));
        assert!(Connections::new(BTreeMap::new()).is_empty());
    }

    struct Silent;

    impl McpTransport for Silent {
        fn request(
            &self,
            _method: &str,
            _params: serde_json::Value,
            _cancel: Option<&termide_agent_core::CancelToken>,
        ) -> Result<serde_json::Value, String> {
            Err("silent".into())
        }

        fn notify(&self, _method: &str, _params: serde_json::Value) -> Result<(), String> {
            Ok(())
        }

        fn listen(&self, _on_message: OnMessage) {}
    }

    #[test]
    fn ready_tools_are_those_of_the_connected_servers_only() {
        let servers = ["docs", "ghost", "github"]
            .into_iter()
            .map(|name| (name.to_string(), McpServerConfig::default()))
            .collect();
        let connections = Connections::new(servers);
        assert!(connections.ready_tools().is_empty());
        let tool = |server: &str, name: &str| -> Arc<dyn Tool> {
            let info = McpToolInfo {
                name: name.to_string(),
                description: String::new(),
                input_schema: serde_json::json!({ "type": "object" }),
                read_only: false,
            };
            Arc::new(McpTool::new(server, info, Arc::new(Silent)))
        };
        {
            let mut entries = connections.lock();
            entries.get_mut("github").unwrap().state = State::Ready(vec![
                tool("github", "get_issue"),
                tool("github", "create_issue"),
            ]);
            entries.get_mut("docs").unwrap().state = State::Ready(vec![tool("docs", "search")]);
            entries.get_mut("ghost").unwrap().state = State::Failed("gone".into());
        }
        let names: Vec<String> = connections
            .ready_tools()
            .iter()
            .map(|tool| tool.name().to_string())
            .collect();
        assert_eq!(
            names,
            ["docs__search", "github__get_issue", "github__create_issue"]
        );
    }
}

#[cfg(test)]
#[cfg(unix)]
mod lifecycle_tests {
    use super::*;
    use std::time::Duration;

    fn stdio(script: &str) -> McpServerConfig {
        McpServerConfig {
            command: Some("sh".into()),
            args: vec!["-c".into(), script.into()],
            timeout_secs: 5,
            ..Default::default()
        }
    }

    fn tool_count(event: LateTools) -> usize {
        match event {
            LateTools::Ready { tools, .. } => tools.len(),
            _ => panic!("expected tools"),
        }
    }

    /// A server that says its tools changed while its first listing is
    /// still under way (its connection not yet kept) is listed again once
    /// it is, rather than the change being dropped.
    #[test]
    fn a_change_announced_while_connecting_is_listed_once_connected() {
        let script = r#"n=0
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2024-11-05","serverInfo":{"name":"sh","version":"0"}}}\n' "$id";;
    *'"tools/list"'*)
      n=$((n+1))
      if [ "$n" = 1 ]; then
        printf '{"jsonrpc":"2.0","method":"notifications/tools/list_changed"}\n'
        sleep 0.3
        printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"a"}]}}\n' "$id"
      else
        printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"a"},{"name":"b"}]}}\n' "$id"
      fi;;
  esac
done"#;
        let connections = Connections::new(BTreeMap::from([("s".to_string(), stdio(script))]));
        let events = connections.subscribe();
        assert_eq!(
            tool_count(events.recv_timeout(Duration::from_secs(5)).unwrap()),
            1
        );
        assert_eq!(
            tool_count(events.recv_timeout(Duration::from_secs(5)).unwrap()),
            2
        );
    }

    /// A server that exits is shown as stopped, and a reload starts it
    /// again even though its configuration did not change.
    #[test]
    fn a_server_that_exits_shows_as_stopped_and_a_reload_restarts_it() {
        let script = r#"while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2024-11-05","serverInfo":{"name":"sh","version":"0"}}}\n' "$id";;
    *'"tools/list"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"a"}]}}\n' "$id"; exit 0;;
  esac
done"#;
        let config = stdio(script);
        let connections = Connections::new(BTreeMap::from([("s".to_string(), config.clone())]));
        let events = connections.subscribe();
        assert_eq!(
            tool_count(events.recv_timeout(Duration::from_secs(5)).unwrap()),
            1
        );
        let started = std::time::Instant::now();
        loop {
            match &connections.status()[0].status {
                McpStatus::Failed(error) => {
                    assert_eq!(error, client::STOPPED);
                    break;
                }
                McpStatus::Ready { .. } => {
                    assert!(started.elapsed() < Duration::from_secs(5), "never stopped");
                    std::thread::sleep(Duration::from_millis(20));
                }
                other => panic!("unexpected {other:?}"),
            }
        }
        let report = connections.reload(BTreeMap::from([("s".to_string(), config)]));
        assert_eq!(report.started, ["s"]);
        assert!(report.kept.is_empty());
    }
}

#[cfg(test)]
mod withheld_tests {
    use super::*;
    use std::time::Duration;

    /// A project's server not approved is listed, never started, and says
    /// what it would run; approved, it connects like any other.
    #[test]
    fn a_withheld_server_waits_for_approval() {
        let config = McpServerConfig {
            command: Some("/nonexistent/termide-mcp-withheld".into()),
            args: vec!["--x".into()],
            from_project: true,
            withheld: true,
            timeout_secs: 2,
            ..Default::default()
        };
        let connections = Connections::new(BTreeMap::from([("p".to_string(), config.clone())]));
        let events = connections.subscribe();
        match events.recv_timeout(Duration::from_secs(2)).unwrap() {
            LateTools::NeedsApproval {
                source,
                launch,
                fingerprint,
            } => {
                assert_eq!(source, "p");
                assert_eq!(launch, "/nonexistent/termide-mcp-withheld --x");
                assert_eq!(fingerprint, config.fingerprint());
            }
            _ => panic!("expected a request for approval"),
        }
        assert_eq!(connections.status()[0].status, McpStatus::NeedsApproval);

        let approved = McpServerConfig {
            withheld: false,
            ..config
        };
        connections.reload(BTreeMap::from([("p".to_string(), approved)]));
        // It is started now: the program is not there, so it fails.
        match events.recv_timeout(Duration::from_secs(5)).unwrap() {
            LateTools::Failed { error, .. } => assert!(error.contains("cannot start"), "{error}"),
            _ => panic!("expected the start to fail"),
        }
    }
}
