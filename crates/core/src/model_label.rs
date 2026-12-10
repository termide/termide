//! How a model is labelled wherever a list of them is shown: the agent
//! panel's model pickers and the settings window's model dropdown.

/// A model's known name: `None` for one that is missing, blank, or just the
/// id again.
pub fn known_name<'a>(id: &str, name: Option<&'a str>) -> Option<&'a str> {
    name.map(str::trim)
        .filter(|name| !name.is_empty() && *name != id)
}

/// The label of one model on its own (the status bar's chip): its name when
/// known, else its id.
pub fn model_label(id: &str, name: Option<&str>) -> String {
    known_name(id, name).unwrap_or(id).to_string()
}

/// The labels of a list of models, `(id, name)` each, in order: a model's
/// name alone; its id when it has no name ([`known_name`]); `name · id` when
/// another model of the list has the same name, so the rows stay apart.
pub fn model_labels<'a>(models: &[(&'a str, Option<&'a str>)]) -> Vec<String> {
    let names: Vec<Option<&str>> = models
        .iter()
        .map(|(id, name)| known_name(id, *name))
        .collect();
    models
        .iter()
        .zip(&names)
        .map(|((id, _), name)| match name {
            None => (*id).to_string(),
            Some(name) if names.iter().filter(|n| **n == Some(name)).count() > 1 => {
                format!("{name} · {id}")
            }
            Some(name) => (*name).to_string(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_without_a_name_shows_its_id() {
        assert_eq!(model_label("gpt-x", None), "gpt-x");
        assert_eq!(model_labels(&[("gpt-x", None)]), ["gpt-x"]);
    }

    #[test]
    fn a_blank_name_counts_as_none() {
        assert_eq!(model_label("gpt-x", Some("  ")), "gpt-x");
        assert_eq!(model_labels(&[("gpt-x", Some(""))]), ["gpt-x"]);
    }

    #[test]
    fn a_name_equal_to_the_id_counts_as_none() {
        assert_eq!(model_label("gpt-x", Some("gpt-x")), "gpt-x");
        assert_eq!(model_labels(&[("gpt-x", Some("gpt-x"))]), ["gpt-x"]);
    }

    #[test]
    fn unique_names_show_alone() {
        assert_eq!(
            model_labels(&[
                ("claude-opus-5", Some("Claude Opus 5")),
                ("claude-sonnet-5", Some("Claude Sonnet 5")),
                ("local", None),
            ]),
            ["Claude Opus 5", "Claude Sonnet 5", "local"]
        );
        assert_eq!(
            model_label("claude-opus-5", Some("Claude Opus 5")),
            "Claude Opus 5"
        );
    }

    #[test]
    fn repeated_names_add_the_id() {
        assert_eq!(
            model_labels(&[
                ("opus", Some("Opus")),
                ("opus[1m]", Some("Opus ")),
                ("sonnet", Some("Sonnet")),
            ]),
            ["Opus · opus", "Opus · opus[1m]", "Sonnet"]
        );
    }
}
