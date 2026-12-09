//! The web service the agents share, and the settings it is built from.

use std::path::PathBuf;
use std::sync::{Arc, PoisonError};

use termide_agent_core::AgentDirs;
use termide_agent_web::{Web, WebConfig};
use termide_config::WebSettings;

/// The web service of the process and the settings it was built from.
static SHARED: std::sync::Mutex<Option<(WebConfig, Arc<Web>)>> = std::sync::Mutex::new(None);

/// The web service the agents share, once an agent panel has created it.
fn current_web() -> Option<Arc<Web>> {
    SHARED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .map(|(_, web)| Arc::clone(web))
}

/// For the AI menu: whether the agents' browser is shown in a window, `None`
/// when there is no browser to show (no agent yet, or no browser at all).
#[must_use]
pub fn web_browser_shown() -> Option<bool> {
    current_web()
        .filter(|web| web.can_show())
        .map(|web| web.is_watching())
}

/// Show or hide the agents' browser window; returns whether it is now shown.
pub(crate) fn toggle_web_browser() -> Option<bool> {
    let web = current_web().filter(|web| web.can_show())?;
    let shown = !web.is_watching();
    web.set_watching(shown);
    Some(shown)
}

/// The web service every agent of the process shares, so one browser serves
/// them all. It is rebuilt only when the settings that shape it change; a
/// panel still holding the old one keeps it until it closes.
pub(super) fn shared_web(settings: &WebSettings, dirs: &AgentDirs) -> Arc<Web> {
    let config = web_config(settings, dirs);
    let mut shared = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
    match shared.as_ref() {
        Some((current, web)) if *current == config => Arc::clone(web),
        _ => {
            let web = Web::new(config.clone());
            *shared = Some((config, Arc::clone(&web)));
            web
        }
    }
}

fn web_config(settings: &WebSettings, dirs: &AgentDirs) -> WebConfig {
    let engine = dirs.web_engine(&settings.engine).and_then(|text| {
        termide_agent_web::Engine::from_toml(&text)
            .map_err(|error| log::warn!("search engine {}: {error}", settings.engine))
            .ok()
    });
    if engine.is_none() {
        log::warn!("no usable search engine named {}", settings.engine);
    }
    WebConfig {
        backend: termide_agent_web::Backend::parse(&settings.backend),
        engine,
        chrome_path: (!settings.chrome_path.trim().is_empty())
            .then(|| PathBuf::from(settings.chrome_path.trim())),
        display: termide_agent_web::Display::parse(&settings.display),
        profile: dirs
            .browser_profile()
            .unwrap_or_else(|| std::env::temp_dir().join("termide-browser")),
    }
}
