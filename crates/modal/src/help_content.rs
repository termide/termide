//! Dynamic help text generator from keybindings configuration.
//!
//! Generates localized help text based on actual keybindings from config,
//! formatted as pseudo-graphic tables that span the full width, for the
//! help window.

use ratatui::{
    style::Style,
    text::{Line, Span},
};
use termide_config::{
    Config, DatabaseKeybindings, EditorKeybindings, FileManagerKeybindings, GitDiffKeybindings,
    GitLogKeybindings, GitStatusKeybindings, GlobalKeybindings, KeyBinding, TerminalKeybindings,
    ViewerKeybindings,
};
use termide_i18n;
use termide_theme::Theme;

/// A single help entry with keybinding and description.
#[derive(Debug)]
pub struct HelpEntry {
    /// Keybinding string, e.g., "Alt+M" or "C / F5"
    pub keys: String,
    /// Translated description of the action
    pub description: String,
}

/// A section of help entries with a header.
#[derive(Debug)]
pub struct HelpSection {
    /// Section header, e.g., "GLOBAL KEYS"
    pub header: String,
    /// List of entries in this section
    pub entries: Vec<HelpEntry>,
    /// The panels (by [`Panel::name`](termide_core::Panel::name)) whose keys
    /// it lists; help opened from one of them starts here.
    pub panels: &'static [&'static str],
}

/// Help formatted for one width and filter.
#[derive(Debug)]
pub struct HelpLines {
    pub lines: Vec<Line<'static>>,
    /// The sections shown, in order: each one's index among the sections
    /// and the line its header is on.
    pub anchors: Vec<(usize, usize)>,
}

impl HelpLines {
    /// The section whose header is at `line` or the nearest above it.
    #[must_use]
    pub fn section_at(&self, line: usize) -> Option<usize> {
        self.anchors
            .iter()
            .take_while(|(_, at)| *at <= line)
            .last()
            .or(self.anchors.first())
            .map(|(section, _)| *section)
    }

    /// The header line of `section`, when it is shown.
    #[must_use]
    pub fn line_of(&self, section: usize) -> Option<usize> {
        self.anchors
            .iter()
            .find(|(s, _)| *s == section)
            .map(|(_, line)| *line)
    }
}

/// Generator for dynamic help content.
pub struct HelpGenerator;

impl HelpGenerator {
    /// Generate help sections from configuration.
    pub fn generate(config: &Config) -> Vec<HelpSection> {
        let t = termide_i18n::t();
        // The global copy key reaches these panels as their copy command.
        let copy = Self::format_keys(&config.general.keybindings.copy);

        vec![
            Self::generate_global_section(&config.general.keybindings, t),
            Self::generate_panel_section(&config.general.keybindings, t),
            Self::generate_navigation_section(t),
            Self::generate_file_manager_section(&config.file_manager.keybindings, t),
            Self::generate_editor_section(
                &config.editor.keybindings,
                &config.viewer.keybindings.toggle_hex,
                t,
            ),
            Self::generate_viewers_section(&config.viewer.keybindings, &copy, t),
            Self::generate_git_status_section(&config.git_status.keybindings, t),
            Self::generate_git_diff_section(&config.git_diff.keybindings, t),
            Self::generate_git_log_section(
                &config.git_log.keybindings,
                &config.file_manager.keybindings,
                t,
            ),
            Self::generate_terminal_section(&config.terminal.keybindings, t),
            Self::generate_agent_section(&copy, t),
            Self::generate_database_section(&config.database.keybindings, t),
            Self::generate_diagnostics_section(&copy, t),
            Self::generate_operations_section(t),
            Self::generate_outline_section(&copy, t),
            Self::generate_references_section(t),
            Self::generate_image_section(t),
        ]
    }

    /// The section listing the keys of the panel named `panel`.
    #[must_use]
    pub fn section_for_panel(sections: &[HelpSection], panel: &str) -> Option<usize> {
        sections.iter().position(|s| s.panels.contains(&panel))
    }

    /// Format keybinding to display string.
    fn format_keys(binding: &Option<KeyBinding>) -> String {
        match binding {
            Some(KeyBinding::Single(s)) => s.clone(),
            Some(KeyBinding::Multiple(v)) => v.join(" / "),
            None => String::new(),
        }
    }

    /// Format a `goto_*_1..9` family as one display string: `Alt+1..9` when
    /// it follows that pattern, otherwise the bound keys in order. Empty when
    /// none is bound.
    fn format_numbered_keys(bindings: [&Option<KeyBinding>; 9]) -> String {
        let keys: Vec<String> = bindings.into_iter().map(Self::format_keys).collect();
        let alt_digits = keys
            .iter()
            .enumerate()
            .all(|(i, k)| *k == format!("Alt+{}", i + 1));
        if alt_digits {
            "Alt+1..9".to_string()
        } else {
            keys.into_iter()
                .filter(|k| !k.is_empty())
                .collect::<Vec<_>>()
                .join(" / ")
        }
    }

    /// Generate global keybindings section (app-level).
    fn generate_global_section(
        kb: &GlobalKeybindings,
        t: &dyn termide_i18n::Translation,
    ) -> HelpSection {
        let entries = vec![
            HelpEntry {
                keys: Self::format_keys(&kb.toggle_menu),
                description: t.help_desc_menu().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.open_help),
                description: t.help_desc_help().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.quit),
                description: t.help_desc_quit().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.detach_instance),
                description: t.help_desc_detach_instance().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.new_file_manager),
                description: t.help_desc_new_file_manager().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.new_terminal),
                description: t.help_desc_new_terminal().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.new_editor),
                description: t.help_desc_new_editor().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.new_journal),
                description: t.help_desc_new_journal().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.new_project),
                description: t.help_desc_new_project().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.open_preferences),
                description: t.help_desc_open_preferences().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.open_projects),
                description: t.help_desc_open_projects().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.open_git_status),
                description: t.help_desc_open_git_status().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.open_outline),
                description: t.help_desc_open_outline().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.open_agent),
                description: t.help_desc_open_agent().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.open_diagnostics),
                description: t.help_desc_open_diagnostics().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.open_git_log),
                description: t.help_desc_open_git_log().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.open_bookmark_add),
                description: t.help_desc_open_bookmark_add().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.open_command_palette),
                description: t.help_desc_command_palette().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.open_path),
                description: t.help_desc_open_path().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.copy),
                description: t.help_desc_edit_copy().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.cut),
                description: t.help_desc_edit_cut().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.paste),
                description: t.help_desc_edit_paste().to_string(),
            },
        ];

        HelpSection {
            header: t.help_global_keys().to_string(),
            entries,
            panels: &[],
        }
    }

    /// Generate panel management section.
    fn generate_panel_section(
        kb: &GlobalKeybindings,
        t: &dyn termide_i18n::Translation,
    ) -> HelpSection {
        let mut entries = vec![
            HelpEntry {
                keys: "Esc".to_string(),
                description: t.help_desc_escape_close().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.close_panel),
                description: t.help_desc_close_panel().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.panel_action_menu),
                description: t.help_desc_panel_action_menu().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.toggle_stack),
                description: t.help_desc_toggle_stack().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.swap_left),
                description: t.help_desc_swap_left().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.swap_right),
                description: t.help_desc_swap_right().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.move_first),
                description: t.help_desc_move_first().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.move_last),
                description: t.help_desc_move_last().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.resize_smaller),
                description: t.help_desc_resize_smaller().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.resize_larger),
                description: t.help_desc_resize_larger().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.toggle_fullscreen_panel),
                description: t.help_desc_toggle_fullscreen_panel().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.panel_grow_vertical),
                description: t.help_desc_panel_grow_vertical().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.panel_shrink_vertical),
                description: t.help_desc_panel_shrink_vertical().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.prev_group),
                description: t.help_desc_prev_group().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.next_group),
                description: t.help_desc_next_group().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.prev_panel),
                description: t.help_desc_prev_panel().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.next_panel),
                description: t.help_desc_next_panel().to_string(),
            },
        ];
        // Switching projects ships unbound: listed once the user binds it.
        let cycle = [&kb.prev_project, &kb.next_project]
            .into_iter()
            .map(Self::format_keys)
            .filter(|keys| !keys.is_empty())
            .collect::<Vec<_>>()
            .join(" / ");
        if !cycle.is_empty() {
            entries.push(HelpEntry {
                keys: cycle,
                description: t.help_desc_cycle_project().to_string(),
            });
        }
        // Jumping by number: projects ship on `Alt+1..9`, panels unbound.
        let numbered = [
            (
                Self::format_numbered_keys(kb.goto_project()),
                t.help_desc_goto_project(),
            ),
            (
                Self::format_numbered_keys(kb.goto_panel()),
                t.help_desc_goto_panel(),
            ),
        ];
        for (keys, description) in numbered {
            if !keys.is_empty() {
                entries.push(HelpEntry {
                    keys,
                    description: description.to_string(),
                });
            }
        }

        HelpSection {
            header: t.help_section_panels().to_string(),
            entries,
            panels: &[],
        }
    }

    /// Generate file manager keybindings section.
    fn generate_file_manager_section(
        kb: &FileManagerKeybindings,
        t: &dyn termide_i18n::Translation,
    ) -> HelpSection {
        let entries = vec![
            HelpEntry {
                keys: "Enter".to_string(),
                description: t.help_desc_edit_file().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.view),
                description: t.help_desc_view_file().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.edit),
                description: t.help_desc_edit_file().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.rename),
                description: t.help_desc_rename().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.copy),
                description: t.help_desc_copy().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.move_item),
                description: t.help_desc_move().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.create_file),
                description: t.help_desc_create_file().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.create_dir),
                description: t.help_desc_create_dir().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.delete),
                description: t.help_desc_trash().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.delete_permanently),
                description: t.help_desc_delete_permanently().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.info),
                description: t.help_desc_show_hover().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.pack),
                description: t.help_desc_pack().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.unpack),
                description: t.help_desc_unpack().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.search),
                description: t.help_desc_search().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.search_content),
                description: t.help_desc_search_content().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.search_replace),
                description: t.help_desc_search_replace().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.go_parent),
                description: t.help_desc_go_parent().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.go_home),
                description: t.help_desc_go_home_dir().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.go_to_path),
                description: t.help_desc_go_to_path().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.switch_directory),
                description: t.help_desc_switch_directory().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.toggle_selection),
                description: t.help_desc_select().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.select_all),
                description: t.help_desc_select_all().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.select_group),
                description: t.help_desc_select_group().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.unselect_group),
                description: t.help_desc_unselect_group().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.invert_selection),
                description: t.help_desc_invert_selection().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.toggle_hidden),
                description: t.help_desc_toggle_hidden().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.open_external),
                description: t.help_desc_open_external().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.refresh),
                description: t.help_desc_refresh().to_string(),
            },
            HelpEntry {
                keys: "/".to_string(),
                description: t.help_desc_tree_search().to_string(),
            },
            HelpEntry {
                keys: "→ / l".to_string(),
                description: t.help_desc_expand_dir().to_string(),
            },
            HelpEntry {
                keys: "← / h".to_string(),
                description: t.help_desc_collapse_dir().to_string(),
            },
        ];

        HelpSection {
            header: t.help_file_manager_keys().to_string(),
            entries,
            panels: &["file_manager"],
        }
    }

    /// Generate editor keybindings section.
    /// `toggle_hex` is configured among the viewer's keys and matched in the
    /// editor, which it swaps for the hex view of its file.
    fn generate_editor_section(
        kb: &EditorKeybindings,
        toggle_hex: &Option<KeyBinding>,
        t: &dyn termide_i18n::Translation,
    ) -> HelpSection {
        let entries = vec![
            HelpEntry {
                keys: Self::format_keys(&kb.save),
                description: t.help_desc_save().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(toggle_hex),
                description: t.help_desc_toggle_hex().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.save_as),
                description: t.help_desc_save_as().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.reload),
                description: t.help_desc_reload().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.undo),
                description: t.help_desc_undo().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.redo),
                description: t.help_desc_redo().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.search),
                description: t.help_desc_search().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.search_next),
                description: t.help_desc_search_next().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.search_prev),
                description: t.help_desc_search_prev().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.replace),
                description: t.help_desc_replace().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.replace_current),
                description: t.help_desc_replace_current().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.replace_all),
                description: t.help_desc_replace_all().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.duplicate_line),
                description: t.help_desc_duplicate_line().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.delete_line),
                description: t.help_desc_delete_line().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.toggle_comment),
                description: t.help_desc_toggle_comment().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.select_all),
                description: t.help_desc_select_all().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.trigger_completion),
                description: t.help_desc_trigger_completion().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.show_hover),
                description: t.help_desc_show_hover().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.goto_definition),
                description: t.help_desc_goto_definition().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.find_references),
                description: t.help_desc_find_references().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.rename_symbol),
                description: t.help_desc_rename_symbol().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.code_action),
                description: t.help_desc_code_action().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.toggle_breakpoint),
                description: t.help_desc_toggle_breakpoint().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.start_debug),
                description: t.help_desc_start_debug().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.next_change),
                description: t.help_desc_next_change().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.prev_change),
                description: t.help_desc_prev_change().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.stage_change),
                description: t.help_desc_stage_change().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.unstage_change),
                description: t.help_desc_unstage_change().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.revert_change),
                description: t.help_desc_revert_change().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.send_to_agent),
                description: t.help_desc_send_to_agent().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.fold),
                description: t.help_desc_fold().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.unfold),
                description: t.help_desc_unfold().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.fold_all),
                description: t.help_desc_fold_all().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.unfold_all),
                description: t.help_desc_unfold_all().to_string(),
            },
            HelpEntry {
                keys: "Ctrl+←/→".to_string(),
                description: t.help_desc_word_nav().to_string(),
            },
            HelpEntry {
                keys: "Ctrl+↑/↓".to_string(),
                description: t.help_desc_paragraph_nav().to_string(),
            },
            HelpEntry {
                keys: "Ctrl+Shift+←/→".to_string(),
                description: t.help_desc_word_select().to_string(),
            },
            HelpEntry {
                keys: "Ctrl+Shift+↑/↓".to_string(),
                description: t.help_desc_paragraph_select().to_string(),
            },
        ];

        HelpSection {
            header: t.help_editor_keys().to_string(),
            entries,
            panels: &["editor"],
        }
    }

    /// Generate git status keybindings section.
    fn generate_git_status_section(
        kb: &GitStatusKeybindings,
        t: &dyn termide_i18n::Translation,
    ) -> HelpSection {
        let entries = vec![
            HelpEntry {
                keys: "Enter".to_string(),
                description: t.help_desc_open_file_editor().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.stage),
                description: t.help_desc_stage_file().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.unstage),
                description: t.help_desc_unstage_file().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.view),
                description: t.help_desc_view_diff().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.edit),
                description: t.help_desc_edit_file().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.revert),
                description: t.help_desc_revert().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.info),
                description: t.help_desc_show_hover().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.refresh),
                description: t.help_desc_refresh().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.toggle_folds),
                description: t.help_desc_toggle_all_folds().to_string(),
            },
            HelpEntry {
                keys: "Tab".to_string(),
                description: t.help_desc_switch_focus().to_string(),
            },
        ];

        HelpSection {
            header: t.help_section_git_status().to_string(),
            entries,
            panels: &["git_status"],
        }
    }

    /// Generate Git Diff section.
    fn generate_git_diff_section(
        kb: &GitDiffKeybindings,
        t: &dyn termide_i18n::Translation,
    ) -> HelpSection {
        let entries = vec![
            HelpEntry {
                keys: Self::format_keys(&kb.toggle_collapse),
                description: t.help_desc_toggle_collapse().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.toggle_folds),
                description: t.help_desc_toggle_all_folds().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.edit),
                description: t.help_desc_open_file_editor().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.toggle_stage),
                description: t.help_desc_toggle_stage().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.stage),
                description: t.help_desc_stage_hunk().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.unstage),
                description: t.help_desc_unstage_hunk().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.discard),
                description: t.help_desc_discard_hunk().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.undo_discard),
                description: t.help_desc_undo_discard().to_string(),
            },
            HelpEntry {
                keys: format!("{} / Shift+↑↓", Self::format_keys(&kb.select_lines)),
                description: t.help_desc_select_lines().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.prev_hunk),
                description: t.help_desc_prev_hunk().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.next_hunk),
                description: t.help_desc_next_hunk().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.keep_all),
                description: t.help_desc_keep_all().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.reject_all),
                description: t.help_desc_reject_all().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.scroll_half_up),
                description: t.help_desc_scroll_half_up().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.scroll_half_down),
                description: t.help_desc_scroll_half_down().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.refresh),
                description: t.help_desc_refresh().to_string(),
            },
        ];

        HelpSection {
            header: t.help_section_git_diff().to_string(),
            entries,
            panels: &["git_diff"],
        }
    }

    /// Generate Git Log section.
    fn generate_git_log_section(
        kb: &GitLogKeybindings,
        fm_kb: &FileManagerKeybindings,
        t: &dyn termide_i18n::Translation,
    ) -> HelpSection {
        let entries = vec![
            HelpEntry {
                keys: "Enter".to_string(),
                description: t.help_desc_view_commit_diff().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.view_diff),
                description: t.help_desc_view_commit_diff().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.info),
                description: t.help_desc_show_hover().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.refresh),
                description: t.help_desc_refresh().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.search),
                description: t.help_desc_search().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&fm_kb.open_external),
                description: t.help_desc_open_external().to_string(),
            },
            HelpEntry {
                keys: "Tab".to_string(),
                description: t.help_desc_switch_focus().to_string(),
            },
            HelpEntry {
                keys: "Shift+Enter".to_string(),
                description: t.help_desc_open_in_browser().to_string(),
            },
        ];

        HelpSection {
            header: t.help_section_git_log().to_string(),
            entries,
            panels: &["git_log"],
        }
    }

    /// Generate terminal keybindings section.
    fn generate_terminal_section(
        kb: &TerminalKeybindings,
        t: &dyn termide_i18n::Translation,
    ) -> HelpSection {
        let entries = vec![
            HelpEntry {
                keys: Self::format_keys(&kb.search),
                description: t.help_desc_search().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.switch_directory),
                description: t.help_desc_switch_directory().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.send_to_agent),
                description: t.help_desc_send_to_agent().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.scroll_up),
                description: t.help_desc_scroll_up().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.scroll_down),
                description: t.help_desc_scroll_down().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.scroll_top),
                description: t.help_desc_scroll_top().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.scroll_bottom),
                description: t.help_desc_scroll_bottom().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.prev_prompt),
                description: t.help_desc_prev_prompt().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.next_prompt),
                description: t.help_desc_next_prompt().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.copy_command_output),
                description: t.help_desc_copy_command_output().to_string(),
            },
        ];

        HelpSection {
            header: t.help_terminal_keys().to_string(),
            entries,
            panels: &["terminal"],
        }
    }

    /// Generate agent panel keybindings section.
    ///
    /// The agent panel's keys are not configurable: they mirror the key
    /// handling in `termide-panel-agent`'s `input.rs`, and the full table in
    /// `doc/en/agent.md`. Prompt editing keys shared by every text field and
    /// the `/` commands (listed by completion) are left out.
    fn generate_agent_section(copy: &str, t: &dyn termide_i18n::Translation) -> HelpSection {
        let entry = |keys: &str, description: &str| HelpEntry {
            keys: keys.to_string(),
            description: description.to_string(),
        };
        let entries = vec![
            entry("Enter", t.help_desc_agent_send()),
            entry(
                "Shift+Enter / Alt+Enter / Ctrl+J",
                t.help_desc_agent_newline(),
            ),
            entry("Esc", t.help_desc_agent_esc()),
            entry("Tab", t.help_desc_agent_tab()),
            entry("Shift+Tab", t.help_desc_agent_mode()),
            entry("Ctrl+O", t.help_desc_agent_fold_all()),
            entry("↑ / ↓", t.help_desc_agent_history()),
            entry("$", t.help_desc_agent_shell()),
            entry("Ctrl+↑↓ / PgUp / PgDn", t.help_desc_agent_scroll()),
            entry("Ctrl+Home / Ctrl+End", t.help_desc_agent_jump()),
            entry(copy, t.help_desc_agent_copy()),
            entry("Ctrl+S", t.help_desc_agent_save()),
            entry("Space / ← / →", t.help_desc_agent_chat_fold()),
            entry("o", t.help_desc_agent_chat_open()),
            entry("O", t.help_desc_agent_chat_open_external()),
            entry("F2", t.help_desc_agent_rename()),
            entry("F3", t.help_desc_agent_info()),
            entry("F4", t.help_desc_agent_rewind()),
            entry("F5", t.help_desc_agent_fork()),
            entry("F6", t.help_desc_agent_switch()),
            entry("Ctrl+F", t.help_desc_agent_find()),
            entry("Ctrl+F", t.help_desc_agent_search_sessions()),
            entry("F7", t.help_desc_agent_new()),
            entry("F8", t.help_desc_agent_delete()),
        ];
        HelpSection {
            header: t.help_section_agent().to_string(),
            entries,
            panels: &["agent"],
        }
    }

    /// Generate database viewer keybindings section.
    fn generate_database_section(
        kb: &DatabaseKeybindings,
        t: &dyn termide_i18n::Translation,
    ) -> HelpSection {
        let entries = vec![
            HelpEntry {
                keys: Self::format_keys(&kb.sort),
                description: t.help_desc_db_sort().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.filter),
                description: t.help_desc_db_filter().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.clear_filter),
                description: t.help_desc_db_clear_filter().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.detail),
                description: t.help_desc_db_detail().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.copy_row),
                description: t.help_desc_db_copy_row().to_string(),
            },
            HelpEntry {
                keys: Self::format_keys(&kb.refresh),
                description: t.help_desc_refresh().to_string(),
            },
            HelpEntry {
                keys: "Tab".to_string(),
                description: t.help_desc_switch_focus().to_string(),
            },
        ];

        HelpSection {
            header: t.help_section_database().to_string(),
            entries,
            panels: &["db"],
        }
    }

    /// Generate navigation section (static keys for all panels).
    fn generate_navigation_section(t: &dyn termide_i18n::Translation) -> HelpSection {
        let entries = vec![
            HelpEntry {
                keys: "↑ / k".to_string(),
                description: t.help_desc_move_up().to_string(),
            },
            HelpEntry {
                keys: "↓ / j".to_string(),
                description: t.help_desc_move_down().to_string(),
            },
            HelpEntry {
                keys: "PgUp / PgDn".to_string(),
                description: t.help_desc_page_scroll().to_string(),
            },
            HelpEntry {
                keys: "Home / g".to_string(),
                description: t.help_desc_home().to_string(),
            },
            HelpEntry {
                keys: "End / G".to_string(),
                description: t.help_desc_end().to_string(),
            },
            HelpEntry {
                keys: "Ctrl+W h/j/k/l".to_string(),
                description: t.help_desc_vim_panel_nav().to_string(),
            },
        ];

        HelpSection {
            header: t.help_section_navigation().to_string(),
            entries,
            panels: &[],
        }
    }

    /// Generate diagnostics panel keybindings section.
    fn generate_diagnostics_section(copy: &str, t: &dyn termide_i18n::Translation) -> HelpSection {
        let entries = vec![
            HelpEntry {
                keys: "Enter".to_string(),
                description: t.help_desc_navigate().to_string(),
            },
            HelpEntry {
                keys: copy.to_string(),
                description: t.help_desc_copy_name().to_string(),
            },
            HelpEntry {
                keys: "F".to_string(),
                description: t.help_desc_toggle_filter().to_string(),
            },
        ];
        HelpSection {
            header: t.help_section_diagnostics().to_string(),
            entries,
            panels: &["diagnostics"],
        }
    }

    /// Generate operations panel keybindings section.
    fn generate_operations_section(t: &dyn termide_i18n::Translation) -> HelpSection {
        let entries = vec![
            HelpEntry {
                keys: "Space".to_string(),
                description: t.help_desc_pause_resume().to_string(),
            },
            HelpEntry {
                // Esc swallows the panel-close shortcut when an
                // operation is selected and routes it to cancel
                // instead — same effect as Delete/F8.
                keys: "Esc / Delete / F8".to_string(),
                description: t.help_desc_cancel_operation().to_string(),
            },
        ];
        HelpSection {
            header: t.help_section_operations().to_string(),
            entries,
            panels: &["operations"],
        }
    }

    /// Generate outline panel keybindings section.
    fn generate_outline_section(copy: &str, t: &dyn termide_i18n::Translation) -> HelpSection {
        let entries = vec![
            HelpEntry {
                keys: "Enter".to_string(),
                description: t.help_desc_navigate().to_string(),
            },
            HelpEntry {
                keys: copy.to_string(),
                description: t.help_desc_copy_name().to_string(),
            },
        ];
        HelpSection {
            header: t.help_section_outline().to_string(),
            entries,
            panels: &["outline"],
        }
    }

    /// Generate references panel keybindings section.
    fn generate_references_section(t: &dyn termide_i18n::Translation) -> HelpSection {
        let entries = vec![HelpEntry {
            keys: "Enter".to_string(),
            description: t.help_desc_navigate().to_string(),
        }];
        HelpSection {
            header: t.help_section_references().to_string(),
            entries,
            panels: &["references"],
        }
    }

    /// Generate image viewer keybindings section.
    fn generate_viewers_section(
        kb: &ViewerKeybindings,
        copy: &str,
        t: &dyn termide_i18n::Translation,
    ) -> HelpSection {
        let toggle = Self::format_keys(&kb.toggle_view);
        let entries = vec![
            HelpEntry {
                keys: toggle,
                description: t.help_desc_viewer_toggle().to_string(),
            },
            HelpEntry {
                keys: "Ctrl+F".to_string(),
                description: t.help_desc_viewer_search().to_string(),
            },
            HelpEntry {
                keys: "Ctrl+R".to_string(),
                description: t.help_desc_viewer_reload().to_string(),
            },
            HelpEntry {
                keys: copy.to_string(),
                description: t.help_desc_viewer_copy().to_string(),
            },
            HelpEntry {
                keys: "Enter / Click".to_string(),
                description: t.help_desc_viewer_follow().to_string(),
            },
            HelpEntry {
                keys: format!("{} / Alt+Click", Self::format_keys(&kb.open_external)),
                description: t.help_desc_viewer_external().to_string(),
            },
            HelpEntry {
                keys: "[ / ]".to_string(),
                description: t.help_desc_viewer_history().to_string(),
            },
        ];
        HelpSection {
            header: t.help_section_viewers().to_string(),
            entries,
            panels: &["markdown", "html"],
        }
    }

    fn generate_image_section(t: &dyn termide_i18n::Translation) -> HelpSection {
        let entries = vec![
            HelpEntry {
                keys: "+ / -".to_string(),
                description: t.help_desc_image_zoom().to_string(),
            },
            HelpEntry {
                keys: "0".to_string(),
                description: t.help_desc_image_fit().to_string(),
            },
            HelpEntry {
                keys: "← ↑ → ↓".to_string(),
                description: t.help_desc_image_pan().to_string(),
            },
            HelpEntry {
                keys: "q".to_string(),
                description: t.help_desc_close_image().to_string(),
            },
        ];
        HelpSection {
            header: t.help_section_image().to_string(),
            entries,
            panels: &["image"],
        }
    }

    /// Format sections as ratatui Lines for direct rendering, keeping only
    /// what `filter` finds. Sections use double-line headers spanning the
    /// full width.
    ///
    /// The filter ignores case and matches an entry's keys or description;
    /// matching a section's header keeps the whole section.
    pub fn format(
        sections: &[HelpSection],
        width: usize,
        theme: &Theme,
        filter: &str,
    ) -> HelpLines {
        let filter = filter.trim().to_lowercase();
        let found = |text: &str| filter.is_empty() || text.to_lowercase().contains(&filter);
        let mut anchors = Vec::new();
        let mut lines = Vec::new();
        let header_style = Style::default().fg(theme.accented_fg);
        let key_style = Style::default().fg(theme.fg);
        let desc_style = Style::default().fg(theme.disabled);

        // Version header: ═══════ Termide x.y.z (hash) ═══════
        let version_text = format!("Termide {}", termide_core::version());
        let version_len = version_text.chars().count();
        let side_padding = width.saturating_sub(version_len + 2) / 2;
        let left_pad = "═".repeat(side_padding);
        let right_pad = "═".repeat(width.saturating_sub(side_padding + version_len + 2));
        lines.push(Line::styled(
            format!("{} {} {}", left_pad, version_text, right_pad),
            header_style,
        ));
        lines.push(Line::from(""));

        for (index, section) in sections.iter().enumerate() {
            let whole = found(&section.header);
            let entries: Vec<&HelpEntry> = section
                .entries
                .iter()
                .filter(|e| !e.keys.is_empty())
                .filter(|e| whole || found(&e.keys) || found(&e.description))
                .collect();
            if entries.is_empty() {
                continue;
            }

            let max_keys_len = section
                .entries
                .iter()
                .map(|e| e.keys.chars().count())
                .max()
                .unwrap_or(0)
                .max(12);

            let header_prefix = format!("═══ {} ", section.header);
            let prefix_len = header_prefix.chars().count();
            let padding = width.saturating_sub(prefix_len);
            anchors.push((index, lines.len()));
            lines.push(Line::styled(
                format!("{}{}", header_prefix, "═".repeat(padding)),
                header_style,
            ));
            lines.push(Line::from(""));

            for entry in entries {
                let keys_padded = Self::pad_string(&entry.keys, max_keys_len + 2);
                lines.push(Line::from(vec![
                    Span::raw("  "),
                    Span::styled(keys_padded, key_style),
                    Span::styled(entry.description.clone(), desc_style),
                ]));
            }

            lines.push(Line::from(""));
        }

        HelpLines { lines, anchors }
    }

    /// Pad string to specified width (character-aware).
    fn pad_string(s: &str, width: usize) -> String {
        let char_count = s.chars().count();
        if char_count >= width {
            s.to_string()
        } else {
            let padding = width - char_count;
            let mut result = s.to_string();
            for _ in 0..padding {
                result.push(' ');
            }
            result
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbered_keys_collapse_alt_digits_and_skip_unbound() {
        let mut config = termide_config::Config::default();
        config.normalize();
        let kb = &config.general.keybindings;
        assert_eq!(
            HelpGenerator::format_numbered_keys(kb.goto_project()),
            "Alt+1..9"
        );
        assert_eq!(HelpGenerator::format_numbered_keys(kb.goto_panel()), "");

        let mut kb = kb.clone();
        kb.goto_panel_2 = Some(KeyBinding::Single("Ctrl+2".into()));
        kb.goto_panel_5 = Some(KeyBinding::Single("Ctrl+5".into()));
        assert_eq!(
            HelpGenerator::format_numbered_keys(kb.goto_panel()),
            "Ctrl+2 / Ctrl+5"
        );
    }

    #[test]
    fn the_help_lists_replace_in_files_and_the_hex_toggle() {
        let mut config = termide_config::Config::default();
        config.normalize();
        let t = termide_i18n::t();
        let sections = HelpGenerator::generate(&config);
        let entry = |panel: &str, description: &str| {
            let section = HelpGenerator::section_for_panel(&sections, panel).unwrap();
            sections[section]
                .entries
                .iter()
                .find(|e| e.description == description)
                .map(|e| e.keys.clone())
        };
        let replace = entry("file_manager", t.help_desc_search_replace());
        let hex = entry("editor", t.help_desc_toggle_hex());
        assert_eq!(
            replace,
            HelpGenerator::format_keys(&config.file_manager.keybindings.search_replace).into()
        );
        assert_eq!(
            hex,
            HelpGenerator::format_keys(&config.viewer.keybindings.toggle_hex).into()
        );
        assert!(!hex.unwrap().is_empty());
    }
}
