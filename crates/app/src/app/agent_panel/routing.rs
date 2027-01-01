//! Where a fresh session `start_session` starts runs: its agent's route,
//! what the model may propose in its place, and the card that asks the user
//! about a proposal.
//!
//! The route itself is [`AiSettings::route_of`]: the user's
//! `[ai.agents.<name>]`, the agent's `AGENT.md`, the session connection's
//! `subagents`, `[ai.subagents]`, the session's own connection. A call may
//! name another connection, model or reasoning level; that runs only once
//! the user agrees on a card, and is refused where no one is there to ask.

use termide_agent_core::{
    AgentDirs, DelegateRoute, Question, QuestionOption, QuestionReply, ThinkingLevel, ToolContext,
};
use termide_agent_tools::{RouteChoice, Routing};
use termide_config::{AgentRoute, AiSettings};

use super::connections::Active;
use super::delegate::defined_route;
use super::port::Port;

/// The session a task is delegated from: its connection, and the model a
/// task routed there without a model of its own runs — the session's, which
/// may be one picked by hand rather than the connection's configured one.
#[derive(Debug, Clone, Default)]
pub(super) struct Delegator {
    pub(super) connection: String,
    pub(super) model: String,
    /// Whether the session is a CLI agent: a task routed to it runs a copy
    /// of its connection, with the configured model.
    pub(super) cli: bool,
}

impl Delegator {
    pub(super) fn of(active: &Active) -> Self {
        Self {
            connection: active.connection.clone(),
            model: active.model.clone(),
            cli: termide_config::is_cli_provider(&active.kind),
        }
    }

    /// The model a task on `connection` runs when its route names none.
    fn own_model(&self, settings: &AiSettings, connection: &str) -> String {
        if connection == self.connection && !self.cli {
            return self.model.trim().to_string();
        }
        settings
            .connections
            .get(connection)
            .map(|connection| connection.model.trim().to_string())
            .unwrap_or_default()
    }

    /// Whether a task on `connection` runs a CLI agent, which names its
    /// reasoning levels its own way.
    fn runs_cli(&self, settings: &AiSettings, connection: &str) -> bool {
        settings.connections.get(connection).map_or(
            connection == self.connection && self.cli,
            termide_config::Connection::is_cli,
        )
    }
}

/// `level` as a reasoning level of termide's own loop.
pub(super) fn loop_level(level: &str) -> Result<ThinkingLevel, String> {
    ThinkingLevel::parse(level).ok_or_else(|| {
        format!(
            "reasoning {level} is no level of termide's loop; it takes {}",
            ThinkingLevel::ALL.map(ThinkingLevel::label).join(", ")
        )
    })
}

/// Whether `route` can run as far as its reasoning level goes: a CLI agent
/// takes a name of its own, termide's loop one of its levels.
fn check_reasoning(
    settings: &AiSettings,
    from: &Delegator,
    route: &AgentRoute,
) -> Result<(), String> {
    if route.reasoning.is_empty() || from.runs_cli(settings, &route.connection) {
        return Ok(());
    }
    loop_level(&route.reasoning).map(|_| ())
}

/// Routes the user asked on a card to remember, waiting for the app to save
/// them in `[ai.agents.<name>]`.
static ROUTES_TO_SAVE: Port<(String, AgentRoute)> = Port::new();

/// The routes the user asked to remember since the last call, by agent, for
/// the app to save in its settings.
pub(crate) fn take_routes_to_save() -> Vec<(String, AgentRoute)> {
    ROUTES_TO_SAVE.take()
}

fn remember_route(agent: &str, route: &AgentRoute) {
    ROUTES_TO_SAVE.send((agent.to_string(), route.clone()));
}

/// `connection · model · reasoning` for the user and the model to read; the
/// model is the one the task runs there when the route names none.
pub(super) fn route_label(settings: &AiSettings, from: &Delegator, route: &AgentRoute) -> String {
    choice_of(&with_own_model(settings, from, route)).label()
}

/// `route` with its model named even when it is the one its connection
/// runs anyway, so a call naming that model asks for nothing the route does
/// not run.
fn with_own_model(settings: &AiSettings, from: &Delegator, route: &AgentRoute) -> AgentRoute {
    let mut route = route.trimmed();
    if route.model.is_empty() {
        route.model = from.own_model(settings, &route.connection);
    }
    route
}

pub(super) fn choice_of(route: &AgentRoute) -> RouteChoice {
    RouteChoice {
        connection: route.connection.clone(),
        model: route.model.clone(),
        reasoning: route.reasoning.clone(),
    }
}

pub(super) fn route_of_choice(choice: &RouteChoice) -> AgentRoute {
    AgentRoute {
        connection: choice.connection.clone(),
        model: choice.model.clone(),
        reasoning: choice.reasoning.clone(),
    }
    .trimmed()
}

/// `choice` as the task's log keeps it. A model named alone is one of
/// `connection`, which the task ran on, and stays with it.
pub(super) fn logged_route(choice: &RouteChoice, connection: &str) -> DelegateRoute {
    let route = route_of_choice(choice);
    let pinned = route.connection.is_empty() && !route.model.is_empty();
    DelegateRoute {
        connection: if pinned {
            connection.to_string()
        } else {
            route.connection
        },
        model: route.model,
        reasoning: route.reasoning,
    }
}

/// The choice a task's log keeps, to run it there again.
pub(super) fn choice_of_logged(route: &DelegateRoute) -> RouteChoice {
    RouteChoice {
        connection: route.connection.clone(),
        model: route.model.clone(),
        reasoning: route.reasoning.clone(),
    }
}

/// Where each of `agents` runs from a session on connection `session`, and
/// the connections a call may name, for `start_session` to list. An agent
/// whose route goes nowhere says why; an external agent runs its own
/// program and shows no route.
pub(super) fn routing(
    settings: &AiSettings,
    dirs: &AgentDirs,
    from: &Delegator,
    agents: &[(String, String)],
) -> Routing {
    let routes = agents
        .iter()
        .filter_map(|(name, _)| {
            let definition = dirs.agent(name);
            if definition.spec.acp.is_some() {
                return None;
            }
            let route = settings
                .route_of(name, &defined_route(&definition), &from.connection)
                .and_then(|route| check_reasoning(settings, from, &route).map(|()| route));
            let label = match route {
                Ok(route) => route_label(settings, from, &route),
                Err(why) => format!("cannot run: {why}"),
            };
            Some((name.clone(), label))
        })
        .collect();
    Routing {
        routes,
        connections: settings
            .subagent_connections()
            .into_iter()
            .map(str::to_string)
            .collect(),
    }
}

/// What the user made of a proposed route.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum RouteAnswer {
    /// Run the task where proposed.
    Start,
    /// Run it there and route the agent there from now on.
    Remember,
    /// Run it on this connection instead.
    Picked(String),
    /// Do not run it; what the user said, if anything.
    Refused(Option<String>),
}

/// Ask the user whether `agent`'s task runs on `asked` instead of its route
/// `routed`; `connections` are the ones it can run on, for a pick of
/// another.
fn ask_route(
    asker: &termide_agent_core::UserAsker,
    settings: &AiSettings,
    from: &Delegator,
    agent: &str,
    asked: &AgentRoute,
    routed: &AgentRoute,
) -> RouteAnswer {
    let t = termide_i18n::t();
    let option = |label: &str, description: String| QuestionOption {
        label: label.to_string(),
        description,
    };
    let question = Question {
        header: t.agent_route_header().to_string(),
        question: t.agent_route_question_fmt(
            agent,
            &route_label(settings, from, asked),
            &route_label(settings, from, routed),
        ),
        options: vec![
            option(
                t.agent_route_start(),
                t.agent_route_start_desc().to_string(),
            ),
            option(
                t.agent_route_choose(),
                t.agent_route_choose_desc().to_string(),
            ),
            option(
                t.agent_route_remember(),
                t.agent_route_remember_desc_fmt(agent),
            ),
            option(
                t.agent_route_dont_start(),
                t.agent_route_dont_start_desc().to_string(),
            ),
        ],
        multi_select: false,
    };
    let answer = match asker.ask(vec![question]) {
        QuestionReply::Answered(mut answers) if !answers.is_empty() => answers.remove(0),
        _ => return RouteAnswer::Refused(None),
    };
    let picked = answer.chosen.first().map(String::as_str);
    if picked == Some(t.agent_route_start()) {
        return RouteAnswer::Start;
    }
    if picked == Some(t.agent_route_remember()) {
        return RouteAnswer::Remember;
    }
    if picked == Some(t.agent_route_choose()) {
        let options = settings
            .subagent_connections()
            .into_iter()
            .map(|name| {
                let mut description = route_label(
                    settings,
                    from,
                    &AgentRoute {
                        connection: name.to_string(),
                        ..AgentRoute::default()
                    },
                );
                if name == routed.connection {
                    description = format!("{description} — {}", t.agent_route_routed());
                }
                option(name, description)
            })
            .collect();
        let pick = Question {
            header: t.agent_route_header().to_string(),
            question: t.agent_route_pick().to_string(),
            options,
            multi_select: false,
        };
        return match asker.ask(vec![pick]) {
            QuestionReply::Answered(answers) => match answers.into_iter().next() {
                Some(answer) => match (answer.chosen.into_iter().next(), answer.custom) {
                    (Some(name), _) => RouteAnswer::Picked(name),
                    (None, Some(own)) if settings.connections.contains_key(own.trim()) => {
                        RouteAnswer::Picked(own.trim().to_string())
                    }
                    (None, own) => RouteAnswer::Refused(own),
                },
                None => RouteAnswer::Refused(None),
            },
            QuestionReply::Declined => RouteAnswer::Refused(None),
        };
    }
    RouteAnswer::Refused(answer.custom.filter(|text| !text.trim().is_empty()))
}

/// Where a fresh session of `agent` runs when the call asked for
/// `requested`: `None` for its route — nothing asked, or what was asked is
/// the route — else the route the user agreed to, after a card. With no one
/// to ask — headless, a subagent, a `/loop` or a `/goal` going — a route of
/// the model's own is refused, as is one the user turned down.
pub(super) fn agree_route(
    settings: &AiSettings,
    dirs: &AgentDirs,
    from: &Delegator,
    agent: &str,
    requested: &RouteChoice,
    ctx: &ToolContext,
) -> Result<Option<RouteChoice>, String> {
    if requested.is_empty() {
        return Ok(None);
    }
    let definition = dirs.agent(agent);
    if definition.spec.acp.is_some() {
        return Err(format!(
            "{agent} is an external agent, which runs its own program: it takes no \
             `connection`, `model` or `reasoning`"
        ));
    }
    let routed = settings.route_of(agent, &defined_route(&definition), &from.connection)?;
    let wanted = route_of_choice(requested);
    if !wanted.connection.is_empty() {
        settings
            .check_subagent_connection(&wanted.connection)
            .map_err(|why| format!("`connection` names {why}"))?;
    }
    let asked = wanted.over(&routed);
    if with_own_model(settings, from, &asked) == with_own_model(settings, from, &routed) {
        return Ok(None);
    }
    // Before the card: a level the task could not run on is no question
    // for the user, nor a route to remember.
    check_reasoning(settings, from, &asked).map_err(|why| format!("`reasoning`: {why}"))?;
    let attended = ctx
        .panel
        .is_some_and(|panel| !termide_panel_agent::live::runs_unattended(panel));
    let Some(asker) = ctx.asker.as_ref().filter(|_| attended) else {
        return Err(format!(
            "{agent} is routed to {}; running it on {} needs the user's consent, and no one \
             is there to give it (a headless run, a /loop or a /goal): start it on its route, \
             leaving `connection`, `model` and `reasoning` out",
            route_label(settings, from, &routed),
            route_label(settings, from, &asked)
        ));
    };
    match ask_route(asker, settings, from, agent, &asked, &routed) {
        RouteAnswer::Start => Ok(Some(choice_of(&asked))),
        // What the call named goes over the user's own route of the agent,
        // so the layers below it go on counting for the rest.
        RouteAnswer::Remember => {
            let own = settings
                .agents
                .get(agent)
                .map(AgentRoute::trimmed)
                .unwrap_or_default();
            remember_route(agent, &wanted.over(&own));
            Ok(Some(choice_of(&asked)))
        }
        // The route's own connection runs as routed; another, its own model.
        RouteAnswer::Picked(connection) if connection == routed.connection => {
            Ok(Some(choice_of(&routed)))
        }
        RouteAnswer::Picked(connection) => {
            let picked = AgentRoute {
                connection,
                ..AgentRoute::default()
            }
            .over(&asked);
            settings
                .check_subagent_connection(&picked.connection)
                .map_err(|why| format!("the user picked {why}"))?;
            Ok(Some(choice_of(&picked)))
        }
        RouteAnswer::Refused(said) => Err(format!(
            "the user did not start {agent} on {}{}; its route is {}: start it there, leaving \
             `connection`, `model` and `reasoning` out, or ask the user",
            route_label(settings, from, &asked),
            said.map(|said| format!(" and said: {said}"))
                .unwrap_or_default(),
            route_label(settings, from, &routed)
        )),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use termide_agent_core::{question_channel, CancelToken, QuestionAnswer, UserAsker};
    use termide_config::Connection;

    use super::*;

    fn settings() -> AiSettings {
        let mut settings = AiSettings::default();
        for (name, provider, model) in [
            ("opus", "anthropic_compatible", "opus"),
            ("local", "openai_compatible", "qwen"),
            ("codex", "codex", ""),
        ] {
            settings.connections.insert(
                name.into(),
                Connection {
                    provider: provider.into(),
                    model: model.into(),
                    ..Connection::default()
                },
            );
        }
        settings.agents.insert(
            "scout".into(),
            AgentRoute {
                connection: "local".into(),
                ..AgentRoute::default()
            },
        );
        settings
    }

    /// A session on connection `connection`, running its configured model.
    fn on(connection: &str) -> Delegator {
        Delegator {
            connection: connection.into(),
            model: connection.into(),
            cli: false,
        }
    }

    fn asked(connection: &str, reasoning: &str) -> RouteChoice {
        RouteChoice {
            connection: connection.into(),
            model: String::new(),
            reasoning: reasoning.into(),
        }
    }

    /// A context on panel `panel` whose user answers each card with
    /// `answer`, given the card's options; the cards seen come back too.
    fn answered(
        panel: u64,
        answer: impl Fn(&Question) -> QuestionReply + Send + 'static,
    ) -> (ToolContext, std::thread::JoinHandle<Vec<Question>>) {
        let (asker, cards): (UserAsker, _) = question_channel(CancelToken::new());
        let seen = std::thread::spawn(move || {
            let mut seen = Vec::new();
            while let Ok(envelope) = cards.recv() {
                let question = envelope.questions[0].clone();
                let _ = envelope.reply.send(answer(&question));
                seen.push(question);
            }
            seen
        });
        let ctx = ToolContext {
            asker: Some(asker),
            panel: Some(panel),
            ..ToolContext::new(Path::new("/tmp").to_path_buf())
        };
        (ctx, seen)
    }

    fn pick(label: &str) -> QuestionReply {
        QuestionReply::Answered(vec![QuestionAnswer {
            chosen: vec![label.to_string()],
            custom: None,
        }])
    }

    /// Nothing asked, or what was asked is the route: no card, the route.
    #[test]
    fn the_route_itself_runs_without_a_card() {
        let dirs = AgentDirs::new(Path::new("/tmp"), None, None);
        let ctx = ToolContext::new(Path::new("/tmp").to_path_buf());
        let settings = settings();
        let run = |requested: &RouteChoice| {
            agree_route(&settings, &dirs, &on("opus"), "scout", requested, &ctx)
        };
        assert_eq!(run(&RouteChoice::default()), Ok(None));
        assert_eq!(run(&asked("local", "")), Ok(None));
        // The connection's own model, named, is still the route.
        let own_model = RouteChoice {
            model: "qwen".into(),
            ..asked("local", "")
        };
        assert_eq!(run(&own_model), Ok(None));
        let codex = run(&asked("codex", "")).unwrap_err();
        assert!(codex.contains("`connection` names"), "{codex}");
    }

    /// Off the route with no one to ask — no asker, no panel, a /loop or a
    /// /goal going — is refused, naming the route.
    #[test]
    fn off_the_route_with_no_one_there_is_refused() {
        let dirs = AgentDirs::new(Path::new("/tmp"), None, None);
        let settings = settings();
        let refused = |ctx: &ToolContext| {
            let why = agree_route(
                &settings,
                &dirs,
                &on("opus"),
                "scout",
                &asked("opus", ""),
                ctx,
            )
            .unwrap_err();
            assert!(why.contains("needs the user's consent"), "{why}");
            assert!(why.contains("routed to local · qwen"), "{why}");
        };
        refused(&ToolContext::new(Path::new("/tmp").to_path_buf()));
        let (ctx, _) = answered(9_101, |_| QuestionReply::Declined);
        refused(&ToolContext {
            panel: None,
            ..ctx.clone()
        });
        termide_panel_agent::live::publish_goal(9_101, true);
        refused(&ctx);
        termide_panel_agent::live::publish_goal(9_101, false);
    }

    /// The card's answers: start where asked, remember it for the role,
    /// choose another connection, or not start at all.
    #[test]
    fn the_card_starts_remembers_picks_or_refuses() {
        let dirs = AgentDirs::new(Path::new("/tmp"), None, None);
        let settings = settings();
        let t = termide_i18n::t();
        let run = |answer: fn(&Question) -> QuestionReply| {
            let (ctx, seen) = answered(9_102, answer);
            let result = agree_route(
                &settings,
                &dirs,
                &on("opus"),
                "scout",
                &asked("opus", "high"),
                &ctx,
            );
            drop(ctx);
            (result, seen.join().unwrap())
        };

        let (started, cards) = run(|_| pick(termide_i18n::t().agent_route_start()));
        assert_eq!(started, Ok(Some(asked("opus", "high"))));
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].options.len(), 4);
        assert!(cards[0].question.contains("scout"), "{}", cards[0].question);

        let _ = take_routes_to_save();
        let (remembered, _) = run(|_| pick(termide_i18n::t().agent_route_remember()));
        assert_eq!(remembered, Ok(Some(asked("opus", "high"))));
        let saved: Vec<_> = take_routes_to_save()
            .into_iter()
            .filter(|(agent, _)| agent == "scout")
            .collect();
        assert_eq!(
            saved,
            vec![(
                "scout".to_string(),
                AgentRoute {
                    connection: "opus".into(),
                    model: String::new(),
                    reasoning: "high".into(),
                }
            )]
        );

        let (picked, cards) = run(|card| {
            let t = termide_i18n::t();
            if card.question == t.agent_route_pick() {
                pick("local")
            } else {
                pick(t.agent_route_choose())
            }
        });
        // Another connection drops what was asked for the first one.
        assert_eq!(picked, Ok(Some(asked("local", ""))));
        assert_eq!(cards.len(), 2);
        let local = cards[1]
            .options
            .iter()
            .find(|option| option.label == "local")
            .unwrap();
        assert!(
            local.description.contains(t.agent_route_routed()),
            "{}",
            local.description
        );
        assert!(cards[1]
            .options
            .iter()
            .all(|option| option.label != "codex"));

        let (refused, _) = run(|_| pick(termide_i18n::t().agent_route_dont_start()));
        let why = refused.unwrap_err();
        assert!(
            why.contains("did not start scout on opus · opus · high"),
            "{why}"
        );
        let (declined, _) = run(|_| QuestionReply::Declined);
        assert!(declined.is_err());
    }

    /// Picking the route's own connection on the card runs the route, its
    /// model and reasoning level included.
    #[test]
    fn picking_the_routed_connection_keeps_the_route() {
        let dirs = AgentDirs::new(Path::new("/tmp"), None, None);
        let mut settings = settings();
        let route = AgentRoute {
            connection: "local".into(),
            model: "qwen-big".into(),
            reasoning: "low".into(),
        };
        settings.agents.insert("scout".into(), route.clone());
        let (ctx, seen) = answered(9_103, |card| {
            let t = termide_i18n::t();
            if card.question == t.agent_route_pick() {
                pick("local")
            } else {
                pick(t.agent_route_choose())
            }
        });
        let picked = agree_route(
            &settings,
            &dirs,
            &on("opus"),
            "scout",
            &asked("opus", ""),
            &ctx,
        );
        drop(ctx);
        assert_eq!(seen.join().unwrap().len(), 2);
        assert_eq!(picked, Ok(Some(choice_of(&route))));
    }

    /// On the session's connection a task with no model of its own runs the
    /// session's model, which the label names and a call naming the
    /// configured one is asked about.
    #[test]
    fn the_session_connection_runs_the_sessions_model() {
        let dirs = AgentDirs::new(Path::new("/tmp"), None, None);
        let settings = settings();
        let from = Delegator {
            model: "opus-picked".into(),
            ..on("opus")
        };
        let routed = settings
            .route_of("plain", &AgentRoute::default(), "opus")
            .unwrap();
        assert_eq!(route_label(&settings, &from, &routed), "opus · opus-picked");
        let ctx = ToolContext::new(Path::new("/tmp").to_path_buf());
        let configured = RouteChoice {
            model: "opus".into(),
            ..asked("opus", "")
        };
        let why = agree_route(&settings, &dirs, &from, "plain", &configured, &ctx).unwrap_err();
        assert!(why.contains("needs the user's consent"), "{why}");
        let picked = RouteChoice {
            model: "opus-picked".into(),
            ..asked("", "")
        };
        assert_eq!(
            agree_route(&settings, &dirs, &from, "plain", &picked, &ctx),
            Ok(None)
        );
    }

    /// A level termide's loop does not have is refused before any card, and
    /// so never remembered; a CLI agent's own name for one is its to judge.
    #[test]
    fn a_reasoning_level_the_loop_lacks_is_refused_before_the_card() {
        let dirs = AgentDirs::new(Path::new("/tmp"), None, None);
        let mut settings = settings();
        settings.connections.insert(
            "claude".into(),
            Connection {
                provider: "claude_code".into(),
                ..Connection::default()
            },
        );
        let (ctx, seen) = answered(9_104, |_| pick(termide_i18n::t().agent_route_remember()));
        let bad = agree_route(
            &settings,
            &dirs,
            &on("opus"),
            "scout",
            &asked("opus", "ultra"),
            &ctx,
        );
        let why = bad.unwrap_err();
        assert!(why.contains("`reasoning`"), "{why}");
        let cli = agree_route(
            &settings,
            &dirs,
            &on("opus"),
            "scout",
            &asked("claude", "ultra"),
            &ctx,
        );
        assert_eq!(cli, Ok(Some(asked("claude", "ultra"))));
        drop(ctx);
        assert_eq!(seen.join().unwrap().len(), 1);
        let _ = take_routes_to_save();
        let mut routes = settings;
        routes.agents.insert(
            "scout".into(),
            AgentRoute {
                reasoning: "ultra".into(),
                ..AgentRoute::default()
            },
        );
        let listed = routing(
            &routes,
            &dirs,
            &on("local"),
            &[("scout".into(), String::new())],
        );
        assert!(
            listed.routes["scout"].starts_with("cannot run: reasoning ultra"),
            "{:?}",
            listed.routes
        );
    }

    /// Remembering keeps what the call named over the user's own route of
    /// the agent, not the route the lower layers resolved.
    #[test]
    fn remembering_saves_what_the_call_named() {
        let dirs = AgentDirs::new(Path::new("/tmp"), None, None);
        let mut settings = settings();
        settings.agents.remove("scout");
        settings.subagents = termide_config::SideModel::from("local");
        let (ctx, _) = answered(9_105, |_| pick(termide_i18n::t().agent_route_remember()));
        let _ = take_routes_to_save();
        let run = agree_route(
            &settings,
            &dirs,
            &on("opus"),
            "keeper",
            &asked("", "high"),
            &ctx,
        );
        assert_eq!(run, Ok(Some(asked("local", "high"))));
        let saved: Vec<_> = take_routes_to_save()
            .into_iter()
            .filter(|(agent, _)| agent == "keeper")
            .collect();
        assert_eq!(
            saved,
            vec![(
                "keeper".to_string(),
                AgentRoute {
                    reasoning: "high".into(),
                    ..AgentRoute::default()
                }
            )]
        );
    }
}
