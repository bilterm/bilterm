pub mod agents_hud;
pub mod agents_list;
pub mod agents_list_keys;
mod agents_window;
pub mod browser_keys;
mod editor_keys;
mod hints_keys;
pub mod chord;
pub mod client_event;
pub mod clipboard_window;
pub mod clipboard_window_keys;
pub mod wall;
pub mod wall_keys;
pub mod prompt_popup;
pub mod group_view_keys;
pub mod group_view_mouse;
pub mod traffic_monitor;
pub mod tray_keys;
pub mod tray_mouse;
pub mod traffic_monitor_keys;
pub mod command_window;
pub mod command_window_keys;
pub mod tab_bar_mouse;
pub mod copy_mode_keys;
pub mod drawer_hover;
mod drawer_drag;
pub mod drawer_navigator;
pub mod encode;
pub mod find_modal;
pub mod session_list_modal;
pub mod tmux_manager_keys;
pub mod director_console;
pub mod director_learning_keys;
pub mod daemon_window;
pub mod fonts_window;
pub mod fonts_window_keys;
mod focus_keys;
pub mod gui_route;
pub mod image_paste;
pub use image_paste::{paste_image_into_pane, paste_uploaded_image_into_pane};
pub mod keyconflict;
pub mod keyconflict_data;
pub mod keyenv;
pub mod keyhint_window;
pub mod keymap;
mod quit_keys;
pub mod keyprofile;
pub(crate) mod keyprofile_ops;
pub mod keyprofile_tables;
pub mod link_mouse;
pub(crate) mod menu_keys;
pub mod modal;
pub mod mouse;
pub mod restore_mouse;
pub mod mouse_media;
mod mouse_focus;
mod overlay_capture;
pub mod mouse_select;
mod url_mouse;
mod scrollbar_mouse;
mod mouse_wm;
pub mod script_studio;
pub mod script_studio_keys;
pub mod session_map;
pub mod session_map_keys;
pub(crate) mod window_mode;
pub mod window_mode_tables;

pub use encode::{
    encode_alternate_scroll_wheel, encode_key_to_pty_bytes, encode_key_to_pty_bytes_full,
    encode_key_to_pty_bytes_with_modes,
};
pub use keymap::{
    DEFAULT_GLOBAL_BINDINGS, DEFAULT_LEADER_BINDINGS, DEFAULT_PANE_BINDINGS,
    default_global_action, default_leader_action, default_pane_action, is_leader_key,
    is_leader_key_with_tmux, normalize_macos_option_key,
};
pub use mouse::{handle_mouse_event, handle_wm_mouse_event};

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::action::Action;
use crate::colon_command::{execute_colon_command, parse_colon_command};
use crate::error::Result;
use crate::input::keymap::{
    handle_wm_shortcut_key, handle_wm_user_binding_or_leader_entry,
};
use crate::input::modal::{
    handle_copy_mode_key, handle_fuzzy_search_key,
    handle_history_popup_key, handle_unsafe_paste_modal_key, handle_wm_modal_key,
};
use crate::pane::CompositePane;
use crate::pty::line_discipline::InputRoutingMode;
use crate::vt::{is_unsafe_paste, sanitize_paste_bytes};
use crate::wm::WindowManager;

/// High-level application actions returned by the input router.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppAction {
    /// Continue running the event loop.
    Continue,
    /// User requested clean application exit (`Ctrl+Q` or `:quit`).
    Quit,
    /// Bytes were dispatched to the active pane's PTY (or floating prompt state mutated).
    Handled,
}

/// Routes a `crossterm::event::KeyEvent` for the active `CompositePane` (`PTY-02..04`, `PANE-01..05`).
pub fn handle_key_event(pane: &mut CompositePane, raw_key: KeyEvent) -> Result<AppAction> {
    pane.refresh_line_discipline();
    let key = normalize_macos_option_key(raw_key, true, &pane.keymap().env());

    // Global emergency quit: Ctrl+Q
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('q') {
        return Ok(AppAction::Quit);
    }

    // If an unsafe raw PTY paste is awaiting user confirmation (FND-01), route keys to the modal first
    if pane.pending_unsafe_paste().is_some() {
        return handle_unsafe_paste_modal_key(pane, key);
    }

    // If keyboard-driven Vi Copy Mode is active on the OutputCanvas (VAL-04), route keys to it first
    if pane.copy_mode().active {
        return handle_copy_mode_key(pane, key);
    }

    // If QuickSelect 3270 Field Hints mode is active on the OutputCanvas (ECO-01), route keys to it first
    if pane.hints_mode().active {
        return hints_keys::handle_pane_key(pane, key);
    }

    // If fuzzy history search is active, route keys to fuzzy search modal first
    if pane.is_prompt_visible() && pane.prompt().fuzzy_search.active {
        return handle_fuzzy_search_key(pane, key);
    }

    // If the Borland Command History Pop-up Window is open, route keys to it first
    if pane.is_prompt_visible() && pane.prompt().history_popup_open {
        return handle_history_popup_key(pane, key);
    }

    // Global manual toggle between CommandPrompt and RawPtyPassthrough: Ctrl+G or F12 (without Shift)
    // Outside the `legacy` profile Ctrl+G is the raw toggle only at the command prompt: in raw
    // passthrough it reaches the child (emacs `C-g`, readline abort); F12 / leader `g` still leave raw.
    let ctrl_g_toggles = pane.keymap().profile() == crate::config::keys::KeyProfileName::Legacy
        || pane.effective_routing_mode() == InputRoutingMode::CommandPrompt;
    if (ctrl_g_toggles && key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('g'))
        || (key.code == KeyCode::F(12) && !key.modifiers.contains(KeyModifiers::SHIFT))
    {
        pane.toggle_manual_raw_override();
        return Ok(AppAction::Handled);
    }

    // Shift+F1..F12 always sends the raw F1..F12 escape sequence directly to the child PTY
    if let KeyCode::F(n @ 1..=12) = key.code
        && key.modifiers == KeyModifiers::SHIFT
    {
        if !pane.keys_locked() {
            let bytes = encode_key_to_pty_bytes_full(
                KeyEvent::new(KeyCode::F(n), KeyModifiers::NONE),
                pane.vt().is_application_cursor(),
                pane.vt().is_backarrow_key_67(),
                pane.vt().kitty_keyboard_flags(),
            );
            if !bytes.is_empty() {
                pane.write_to_pty(&bytes)?;
            }
        }
        return Ok(AppAction::Handled);
    }

    // Global 3-way mode cycle (Floating Prompt -> Fixed Prompt -> Regular Terminal -> Floating Prompt):
    // Active in CommandPrompt mode, manual RegularTerminal mode, and false-positive !ECHO PTY wrappers (asciinema)
    // when not inside a DECSET 1049 ALT_SCREEN app like htop/vim or an active canvas password prompt.
    if !pane.vt().is_alternate_screen()
        && !pane.is_active_canvas_password_prompt()
        && ((key.code == KeyCode::F(4) && key.modifiers.is_empty())
            || (pane.keymap().alt_layer()
                && key.modifiers.contains(KeyModifiers::ALT)
                && matches!(key.code, KeyCode::Char('e') | KeyCode::Char('E'))))
    {
        pane.cycle_prompt_mode();
        return Ok(AppAction::Handled);
    }

    // When in RawPtyPassthrough (including DECSET 1049 alternate screen apps like vim/htop/emacs),
    // allow copying an active mouse canvas selection with Ctrl+C, pasting with Ctrl+Shift+V / Shift+Insert,
    // and starting/toggling Rectangular Copy Mode (:rect mode / Alt+R / Shift+Arrows) before passing keys to the child PTY.
    if pane.effective_routing_mode() == InputRoutingMode::RawPtyPassthrough {
        if key.modifiers.contains(KeyModifiers::SHIFT)
            && matches!(
                key.code,
                KeyCode::Left | KeyCode::Right | KeyCode::Up | KeyCode::Down
            )
            && (pane.copy_mode().rect_mode || key.modifiers.contains(KeyModifiers::ALT))
        {
            pane.enter_rect_copy_mode();
            return handle_copy_mode_key(pane, key);
        }
        if !pane.vt().is_alternate_screen() && !pane.is_active_canvas_password_prompt() {
            if pane.keymap().alt_layer()
                && key.modifiers.contains(KeyModifiers::ALT)
                && matches!(key.code, KeyCode::Char('r') | KeyCode::Char('R'))
            {
                pane.enter_rect_copy_mode();
                return Ok(AppAction::Handled);
            }
            if (pane.keymap().alt_layer()
                && key.modifiers.contains(KeyModifiers::ALT)
                && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('C')))
                || (key.code == KeyCode::F(8) && key.modifiers.is_empty())
                || (key.modifiers == KeyModifiers::CONTROL && key.code == KeyCode::Up)
            {
                pane.enter_copy_mode();
                return Ok(AppAction::Handled);
            }
        }
        if key.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('C'))
            && pane.copy_mode().has_selection()
        {
            let _ = pane.yank_copy_selection();
            return Ok(AppAction::Handled);
        }
        if crate::input::keymap::COPY_ENTRY_CHORDS
            .iter()
            .any(|(m, c, _)| *m == key.modifiers && *c == key.code)
        {
            if pane.copy_mode().has_selection() {
                let _ = pane.yank_copy_selection();
            } else {
                pane.enter_copy_mode();
            }
            return Ok(AppAction::Handled);
        }
        let is_ctrl_shift_v = key.modifiers.contains(KeyModifiers::CONTROL)
            && key.modifiers.contains(KeyModifiers::SHIFT)
            && matches!(key.code, KeyCode::Char('v') | KeyCode::Char('V'));
        let is_shift_insert =
            key.modifiers.contains(KeyModifiers::SHIFT) && key.code == KeyCode::Insert;
        if is_ctrl_shift_v || is_shift_insert {
            return paste_clipboard_into_pane(pane);
        }
        let is_plain_ctrl_v = key.modifiers == KeyModifiers::CONTROL
            && matches!(key.code, KeyCode::Char('v') | KeyCode::Char('V') | KeyCode::Char('\x16'));
        if is_plain_ctrl_v && pane.smart_ctrl_v_paste() {
            match crate::clipboard::probe_system_clipboard_mime() {
                crate::clipboard::ClipboardMimeProbe::Media { mime, bytes_len } => {
                    if image_paste::smart_ctrl_v_image(pane, &mime) {
                        return Ok(AppAction::Handled);
                    }
                    pane.record_media_passthrough(mime, bytes_len);
                }
                crate::clipboard::ClipboardMimeProbe::Text => {
                    return paste_clipboard_into_pane(pane);
                }
                crate::clipboard::ClipboardMimeProbe::Empty => {
                    if !pane.prompt().yank_buffer.is_empty()
                        || !pane.prompt().yank_history.is_empty()
                    {
                        return paste_clipboard_into_pane(pane);
                    }
                }
            }
        }
        if pane.keys_locked() {
            pane.set_status_message(Some(
                "🔒 PROTECTED: Pane is locked read-only (:lock off or Ctrl+X l to unlock)"
                    .to_string(),
            ));
            return Ok(AppAction::Handled);
        }
        let bytes = encode_key_to_pty_bytes_full(
            raw_key,
            pane.vt().is_application_cursor(),
            pane.vt().is_backarrow_key_67(),
            pane.vt().kitty_keyboard_flags(),
        );
        if !bytes.is_empty() {
            pane.write_to_pty(&bytes)?;
        }
        return Ok(AppAction::Handled);
    }

    if let Some(action) = handle_pane_alt_or_fkey_shortcut(pane, key)? {
        return Ok(action);
    }

    handle_command_prompt_key(pane, key)
}

fn handle_command_prompt_key(pane: &mut CompositePane, key: KeyEvent) -> Result<AppAction> {
    if key.modifiers.contains(KeyModifiers::SHIFT) {
        if matches!(
            key.code,
            KeyCode::Left | KeyCode::Right | KeyCode::Up | KeyCode::Down
        ) && (key.modifiers.contains(KeyModifiers::ALT)
            || (pane.copy_mode().rect_mode && pane.prompt().input.is_empty()))
        {
            pane.enter_rect_copy_mode();
            return handle_copy_mode_key(pane, key);
        }
        let word_mod = key.modifiers.contains(KeyModifiers::CONTROL)
            || key.modifiers.contains(KeyModifiers::ALT);
        match key.code {
            KeyCode::Enter => {
                pane.prompt_mut().insert_newline();
                return Ok(AppAction::Handled);
            }
            KeyCode::PageUp => {
                pane.prompt_mut().scroll_up(2);
                return Ok(AppAction::Handled);
            }
            KeyCode::PageDown => {
                pane.prompt_mut().scroll_down(2);
                return Ok(AppAction::Handled);
            }
            KeyCode::Left => {
                if word_mod {
                    pane.prompt_mut().select_word_left();
                } else {
                    pane.prompt_mut().select_left();
                }
                return Ok(AppAction::Handled);
            }
            KeyCode::Right => {
                if word_mod {
                    pane.prompt_mut().select_word_right();
                } else {
                    pane.prompt_mut().select_right();
                }
                return Ok(AppAction::Handled);
            }
            KeyCode::Up => {
                pane.prompt_mut().select_up();
                return Ok(AppAction::Handled);
            }
            KeyCode::Down => {
                pane.prompt_mut().select_down();
                return Ok(AppAction::Handled);
            }
            KeyCode::Home => {
                pane.prompt_mut().select_home();
                return Ok(AppAction::Handled);
            }
            KeyCode::End => {
                pane.prompt_mut().select_end();
                return Ok(AppAction::Handled);
            }
            KeyCode::Insert => {
                return paste_clipboard_into_pane(pane);
            }
            KeyCode::Delete => {
                if let Some(cut) = pane.prompt_mut().cut_selection_or_line() {
                    pane.record_yank_with_source(
                        crate::wm::clipboard_registry::ClipboardSource::PromptCut,
                        &cut,
                    );
                    pane.set_status_message(Some(format!(
                        "Cut {} chars to clipboard",
                        cut.chars().count()
                    )));
                }
                return Ok(AppAction::Handled);
            }
            _ => {}
        }
    }

    if key.modifiers.contains(KeyModifiers::CONTROL) {
        match key.code {
            KeyCode::Up => {
                pane.enter_copy_mode();
                return Ok(AppAction::Handled);
            }
            KeyCode::Left => {
                pane.prompt_mut().move_word_left();
                return Ok(AppAction::Handled);
            }
            KeyCode::Right => {
                pane.prompt_mut().move_word_right();
                return Ok(AppAction::Handled);
            }
            KeyCode::Char('r') => {
                pane.prompt_mut().open_fuzzy_search();
                return Ok(AppAction::Handled);
            }
            KeyCode::Char('c') | KeyCode::Char('C') => {
                if pane.prompt().has_selection() {
                    if let Some(copied) = pane.prompt_mut().copy_selection() {
                        pane.record_yank_with_source(
                            crate::wm::clipboard_registry::ClipboardSource::PromptCopy,
                            &copied,
                        );
                        pane.prompt_mut().clear_selection();
                        pane.set_status_message(Some(format!(
                            "Copied {} chars to clipboard",
                            copied.chars().count()
                        )));
                    }
                    return Ok(AppAction::Handled);
                }
                if pane.copy_mode().has_selection() {
                    let _ = pane.yank_copy_selection();
                    return Ok(AppAction::Handled);
                }
                // If a foreground subcommand (e.g. `tail -f /dev/random`) is running or the prompt is empty,
                // forward SIGINT (0x03) to the PTY; also clear any partial prompt text and running banner.
                let has_fg_sub = pane.has_foreground_subcommand();
                let prompt_was_empty = pane.prompt().input.is_empty();
                pane.prompt_mut().running_command = None;
                if !prompt_was_empty {
                    pane.prompt_mut().clear_line();
                    let y = pane.prompt().yank_buffer.clone();
                    pane.record_yank_with_source(
                        crate::wm::clipboard_registry::ClipboardSource::PromptCut,
                        &y,
                    );
                }
                if prompt_was_empty || has_fg_sub {
                    pane.write_to_pty(&[0x03])?;
                }
                return Ok(AppAction::Handled);
            }
            KeyCode::Char('v') | KeyCode::Char('V') => {
                return paste_clipboard_into_pane(pane);
            }
            KeyCode::Char('u') => {
                pane.prompt_mut().clear_line();
                let y = pane.prompt().yank_buffer.clone();
                pane.record_yank_with_source(
                    crate::wm::clipboard_registry::ClipboardSource::PromptCut,
                    &y,
                );
                return Ok(AppAction::Handled);
            }
            KeyCode::Char('k') => {
                let had_sel = pane.prompt().has_selection();
                pane.prompt_mut().kill_to_end_of_line();
                let y = pane.prompt().yank_buffer.clone();
                pane.record_yank_with_source(
                    crate::wm::clipboard_registry::ClipboardSource::PromptCut,
                    &y,
                );
                if had_sel {
                    pane.set_status_message(Some(format!(
                        "Cut {} chars to clipboard",
                        y.chars().count()
                    )));
                }
                return Ok(AppAction::Handled);
            }
            KeyCode::Char('w') => {
                let had_sel = pane.prompt().has_selection();
                pane.prompt_mut().kill_prev_word();
                let y = pane.prompt().yank_buffer.clone();
                pane.record_yank_with_source(
                    crate::wm::clipboard_registry::ClipboardSource::PromptCut,
                    &y,
                );
                if had_sel {
                    pane.set_status_message(Some(format!(
                        "Cut {} chars to clipboard",
                        y.chars().count()
                    )));
                }
                return Ok(AppAction::Handled);
            }
            KeyCode::Char('y') => {
                pane.prompt_mut().yank();
                return Ok(AppAction::Handled);
            }
            KeyCode::Char('z') => {
                pane.prompt_mut().undo();
                return Ok(AppAction::Handled);
            }
            KeyCode::Char('a') | KeyCode::Char('A') => {
                if key.modifiers.contains(KeyModifiers::SHIFT)
                    || (pane.prompt().cursor_row == 0
                        && pane.prompt().cursor_col == 0
                        && !pane.prompt().input.is_empty())
                {
                    pane.prompt_mut().select_all();
                    pane.set_status_message(Some("Selected all prompt text".to_string()));
                } else {
                    pane.prompt_mut().move_cursor_home();
                }
                return Ok(AppAction::Handled);
            }
            KeyCode::Char('e') => {
                pane.prompt_mut().move_cursor_end();
                return Ok(AppAction::Handled);
            }
            KeyCode::Char('d') => {
                if pane.prompt().input.is_empty() {
                    pane.write_to_pty(&[0x04])?;
                } else {
                    pane.prompt_mut().delete_char();
                }
                return Ok(AppAction::Handled);
            }
            _ => {}
        }
    }

    match key.code {
        KeyCode::Enter => {
            if pane.is_page_holding() && pane.prompt().input.is_empty() {
                pane.scroll_page_advance();
                return Ok(AppAction::Handled);
            }
            let current_text = pane.prompt().text();
            // Check for in-prompt :command execution first (PANE-03, PANE-05)
            if let Some(cmd_res) = parse_colon_command(&current_text) {
                let _ = pane.prompt_mut().take_submission();
                match cmd_res {
                    Ok(cmd) => {
                        if run_pane_command(pane, cmd) {
                            return Ok(AppAction::Quit);
                        }
                    }
                    Err(err_msg) => {
                        pane.set_status_message(Some(err_msg));
                    }
                }
                return Ok(AppAction::Handled);
            }

            if pane.keys_locked() {
                let _ = pane.submit_prompt();
                return Ok(AppAction::Handled);
            }

            // An API caller's text stays off a password prompt whoever presses Enter.
            if pane.prompt().is_api_typed()
                && let Err(why) = pane.injection_check(false)
            {
                pane.set_status_message(Some(format!("{why}; the text in the prompt was typed over the API")));
                return Ok(AppAction::Handled);
            }
            pane.submit_prompt()?;
            Ok(AppAction::Handled)
        }
        KeyCode::Tab => {
            pane.complete_prompt_tab(key.modifiers.contains(KeyModifiers::SHIFT));
            Ok(AppAction::Handled)
        }
        KeyCode::BackTab => {
            pane.complete_prompt_tab(true);
            Ok(AppAction::Handled)
        }
        KeyCode::Esc => {
            pane.prompt_mut().completion.clear();
            pane.prompt_mut().clear_selection();
            pane.copy_mode_mut().clear_selection();
            Ok(AppAction::Handled)
        }
        KeyCode::Backspace => {
            pane.prompt_mut().backspace();
            Ok(AppAction::Handled)
        }
        KeyCode::Delete => {
            pane.prompt_mut().delete_char();
            Ok(AppAction::Handled)
        }
        KeyCode::Left => {
            pane.prompt_mut().move_cursor_left();
            Ok(AppAction::Handled)
        }
        KeyCode::Right => {
            pane.prompt_mut().move_cursor_right();
            Ok(AppAction::Handled)
        }
        KeyCode::Home => {
            pane.prompt_mut().move_cursor_home();
            Ok(AppAction::Handled)
        }
        KeyCode::End => {
            pane.prompt_mut().move_cursor_end();
            Ok(AppAction::Handled)
        }
        KeyCode::Up => {
            if !pane.prompt_mut().move_cursor_up() {
                pane.prompt_mut().history_prev();
            }
            Ok(AppAction::Handled)
        }
        KeyCode::Down => {
            if !pane.prompt_mut().move_cursor_down() {
                pane.prompt_mut().history_next();
            }
            Ok(AppAction::Handled)
        }
        KeyCode::PageUp => {
            if pane.scroll_mode() == crate::pane::PaneScrollMode::BlockPage {
                pane.scroll_page_back();
            } else {
                pane.scroll_up_in_mode(5);
            }
            Ok(AppAction::Handled)
        }
        KeyCode::PageDown => {
            if pane.scroll_mode() == crate::pane::PaneScrollMode::BlockPage {
                pane.scroll_page_advance();
            } else {
                pane.scroll_down_in_mode(5);
            }
            Ok(AppAction::Handled)
        }
        KeyCode::Char(ch) => {
            if pane.scroll_mode() == crate::pane::PaneScrollMode::BlockPage
                && pane.prompt().input.is_empty()
            {
                if ch == ' ' && pane.is_page_holding() {
                    pane.scroll_page_advance();
                    return Ok(AppAction::Handled);
                }
                if ch == 'b'
                    && (pane.is_page_holding() || pane.vt_mut().scrollback_used_rows() > 0)
                {
                    pane.scroll_page_back();
                    return Ok(AppAction::Handled);
                }
                if ch == 'c' && pane.is_page_holding() {
                    pane.clear_page_hold();
                    return Ok(AppAction::Handled);
                }
            }
            pane.prompt_mut().insert_char(ch);
            Ok(AppAction::Handled)
        }
        _ => Ok(AppAction::Continue),
    }
}

/// Routes a `Event::Paste` payload for the whole workspace: open WM modals (`rename_dialog`,
/// `Palette`, `Find`, prompt fuzzy search) and floating utility windows get first refusal,
/// otherwise the text is pasted into the active pane via [`handle_paste_event`].
pub fn handle_wm_paste_event(wm: &mut WindowManager, pasted_text: &str) -> Result<AppAction> {
    wm.settle_api_typed();
    if wm.quit_confirm().is_some() {
        return Ok(AppAction::Handled);
    }
    if wm.rename_dialog_open() {
        wm.handle_rename_dialog_paste(pasted_text);
        return Ok(AppAction::Handled);
    }
    let clean_single_line = || -> String {
        sanitize_paste_bytes(pasted_text)
            .chars()
            .filter(|c| !c.is_control())
            .collect()
    };
    match wm.modal_mut() {
        crate::wm::Modal::Palette { query, selected }
        | crate::wm::Modal::Find { query, selected, .. }
        | crate::wm::Modal::SessionList { query, selected } => {
            let clean = clean_single_line();
            if !clean.is_empty() {
                query.push_str(&clean);
                *selected = 0;
            }
            return Ok(AppAction::Handled);
        }
        crate::wm::Modal::PromptPopup => {
            prompt_popup::paste(wm, pasted_text);
            return Ok(AppAction::Handled);
        }
        crate::wm::Modal::DirectorConsole => { director_console::handle_director_console_paste(wm, pasted_text); return Ok(AppAction::Handled); }
        _ => {}
    }
    if wm.active_pane().prompt().fuzzy_search.active {
        let clean = clean_single_line();
        for ch in clean.chars() {
            wm.active_pane_mut().prompt_mut().push_fuzzy_query_char(ch);
        }
        return Ok(AppAction::Handled);
    }
    if let Some(action) = agents_window::handle_agents_window_paste(wm, pasted_text) {
        return Ok(action);
    }
    if let Some(res) = overlay_capture::capture_paste(wm, pasted_text) {
        return res;
    }
    if let Some(action) = browser_keys::handle_browser_paste(wm, pasted_text).or_else(|| editor_keys::handle_editor_paste(wm, pasted_text)) {
        return Ok(action);
    }
    if !pasted_text.is_empty() {
        wm.active_pane_mut().record_clipboard_event(
            crate::wm::clipboard_registry::ClipboardSource::SystemPaste,
            pasted_text.to_string(),
        );
    }
    let res = handle_paste_event(wm.active_pane_mut(), pasted_text);
    wm.sync_clipboard_records();
    res
}

/// Reads the OS clipboard via [`crate::clipboard::get_system_clipboard`] (falling back to the
/// pane's internal `yank_buffer`) and routes it through [`handle_paste_event`] (`PTY-04`, `DECSET 2004`).
pub fn paste_clipboard_into_pane(pane: &mut CompositePane) -> Result<AppAction> {
    let sys_clip = crate::clipboard::get_system_clipboard_with_author().filter(|(s, _)| !s.is_empty());
    let used_fallback = sys_clip.is_none();
    let (clip, from_api) = sys_clip.unwrap_or_else(|| {
        if !pane.prompt().yank_buffer.is_empty() {
            let t = pane.prompt().yank_buffer.clone();
            let api = pane.prompt().is_yank_api(&t);
            (t, api)
        } else {
            let t = pane.prompt().yank_history.first().cloned().unwrap_or_default();
            let api = pane.prompt().is_yank_api(&t);
            (t, api)
        }
    });
    if clip.is_empty() {
        pane.set_status_message(Some("Clipboard is empty".to_string()));
        return Ok(AppAction::Handled);
    }
    if used_fallback {
        crate::clipboard::set_system_clipboard_with_author(&clip, from_api);
    }
    pane.record_clipboard_event(
        crate::wm::clipboard_registry::ClipboardSource::SystemPaste,
        clip.clone(),
    );
    handle_paste_event_with_author(pane, &clip, from_api)
}

/// Routes a `crossterm::event::Event::Paste` payload (`PTY-04`, `DECSET 2004`, `FND-01`).
///
/// - Always sanitizes dangerous C0/DEL control bytes via `sanitize_paste_bytes` (`FND-01`).
/// - In `CommandPrompt` mode: inserts sanitized text directly into `FloatingPromptState` without
///   auto-executing newlines so the user can inspect/edit pasted scripts before pressing `Enter`.
/// - In `RawPtyPassthrough` mode: when the child TUI/shell has bracketed paste (`?2004h`) enabled,
///   bypasses the multi-line confirmation modal and wraps the sanitized payload cleanly in
///   `\x1b[200~...\x1b[201~`. When unbracketed (`!bracketed`) and multi-line, stages
///   `pending_unsafe_paste` for user confirmation.
pub fn handle_paste_event(pane: &mut CompositePane, pasted_text: &str) -> Result<AppAction> {
    handle_paste_event_with_author(pane, pasted_text, false)
}

/// Like [`handle_paste_event`], preserving an explicit `api_typed` author mark for prompt pastes.
pub fn handle_paste_event_with_author(
    pane: &mut CompositePane,
    pasted_text: &str,
    api_typed: bool,
) -> Result<AppAction> {
    pane.refresh_line_discipline();
    let sanitized = sanitize_paste_bytes(pasted_text);
    match pane.effective_routing_mode() {
        InputRoutingMode::CommandPrompt => {
            pane.prompt_mut().insert_str_with_author(&sanitized, api_typed);
            Ok(AppAction::Handled)
        }
        InputRoutingMode::RawPtyPassthrough => {
            if pane.keys_locked() {
                pane.set_status_message(Some(
                    "🔒 PROTECTED: Pane is locked read-only (:lock off or Ctrl+X l to unlock)"
                        .to_string(),
                ));
                return Ok(AppAction::Handled);
            }
            let bracketed = pane.vt().is_bracketed_paste();
            if bracketed {
                let clean = sanitized.replace("\x1b[200~", "").replace("\x1b[201~", "");
                let mut framed = Vec::with_capacity(clean.len() + 12);
                framed.extend_from_slice(b"\x1b[200~");
                framed.extend_from_slice(clean.as_bytes());
                framed.extend_from_slice(b"\x1b[201~");
                pane.write_to_pty(&framed)?;
                return Ok(AppAction::Handled);
            }
            if is_unsafe_paste(pasted_text, false) {
                if let Err(why) = pane.api_write_gate() {
                    pane.set_status_message(Some(why));
                    return Ok(AppAction::Handled);
                }
                if pane.is_injection_password_locked() {
                    pane.set_status_message(Some(
                        "Refused multi-line paste at password prompt (!ECHO LOCK)".to_string(),
                    ));
                    return Ok(AppAction::Handled);
                }
                pane.set_pending_unsafe_paste(Some(pasted_text.to_string()));
                pane.set_status_message(Some(
                    "UNSAFE MULTI-LINE PASTE DETECTED: Press [y/Enter] to confirm or [n/Esc] to cancel"
                        .to_string(),
                ));
                return Ok(AppAction::Handled);
            }
            pane.write_to_pty(sanitized.as_bytes())?;
            Ok(AppAction::Handled)
        }
    }
}

/// Routes a `KeyEvent` across the multi-pane `WindowManager` (`WM-01..05`, `ARCH-R01.2`).
pub fn handle_wm_key_event(wm: &mut WindowManager, raw_key: KeyEvent) -> Result<AppAction> {
    wm.reset_cursor_blink();
    wm.settle_api_typed();
    let out = handle_wm_key_event_inner(wm, raw_key);
    if !wm.api_is_typing() {
        wm.settle_api_typed();
    }
    out
}

fn handle_wm_key_event_inner(wm: &mut WindowManager, raw_key: KeyEvent) -> Result<AppAction> {
    let key = normalize_macos_option_key(raw_key, wm.config().macos_option_as_alt, &wm.key_env());
    if let Some(action) = overlay_capture::before_routing(wm, key) {
        return Ok(action);
    }

    // Global emergency quit: Ctrl+Q (Ctrl+Alt+Q is the remote tmux manager chord)
    if key.modifiers.contains(KeyModifiers::CONTROL)
        && !key.modifiers.contains(KeyModifiers::ALT)
        && key.code == KeyCode::Char('q')
    {
        return wm.apply(Action::Quit);
    }

    // Holding a chord the WM consumes as a toggle fires once. Keys forwarded to the pane keep auto-repeating.
    if raw_key.kind == KeyEventKind::Repeat && keymap::is_wm_toggle_chord(wm, key) {
        return Ok(AppAction::Handled);
    }

    if let Some(action) = browser_keys::handle_browser_chrome_key(wm, key) {
        return Ok(action);
    }

    // Active WM modal overlays (Help, Inspector, Palette, Menu Bar)
    if let Some(action) = handle_wm_modal_key(wm, key)? {
        return Ok(action);
    }

    // A pending leader (`Ctrl+B` / `Ctrl+X`) or meta prefix (`:send --meta`) takes this key
    if let Some(action) = keymap::handle_pending_prefix(wm, key)? {
        return Ok(action);
    }

    if let Some(action) = handle_wm_user_binding_or_leader_entry(wm, key)? {
        return Ok(action);
    }

    // Reserved chords (Ctrl+Alt+A) and `Primary` chords win even over raw PTY passthrough.
    let km = wm.keymap();
    if let Some(action) = keymap::reserved_global_action(&km, key).or_else(|| km.primary_action(key)) {
        return wm.apply(action);
    }
    if let Some(action) = browser_keys::forward_browser_viewport_key(wm, key).or_else(|| editor_keys::handle_editor_key(wm, key)) {
        return Ok(action);
    }

    // Refresh active pane line discipline before deciding whether F1..F10 / Alt+<key> should pass through to Raw PTY
    wm.active_pane_mut().refresh_line_discipline();
    if wm.active_pane().copy_mode().active
        || wm.active_pane().hints_mode().active
        || wm.active_pane().pending_unsafe_paste().is_some()
    {
        return dispatch_pane_key(wm, key);
    }

    let in_raw_passthrough = wm.active_pane().effective_routing_mode()
        == InputRoutingMode::RawPtyPassthrough;

    if in_raw_passthrough {
        return dispatch_pane_key(wm, raw_key);
    }

    // Global WM shortcuts (Palette, Quake, F1..F10, Alt-chords)
    if let Some(action) = handle_wm_shortcut_key(wm, key)? {
        return Ok(action);
    }

    if let Some(action) = handle_wm_enter_submission(wm, key)? {
        return Ok(action);
    }

    dispatch_pane_key(wm, key)
}

fn dispatch_pane_key(wm: &mut WindowManager, key: KeyEvent) -> Result<AppAction> {
    // The single exit from key routing to a pane: a window that holds the keyboard keeps the key.
    if overlay_capture::window_keeps_key(wm, key) {
        wm.note_key_refused();
        return Ok(AppAction::Handled);
    }
    let smart = wm.config().smart_ctrl_v_paste;
    let images = wm.config().clipboard.images.settings();
    let km = wm.keymap();
    wm.active_pane_mut().set_smart_ctrl_v_paste(smart);
    wm.active_pane_mut().set_image_paste(images);
    wm.active_pane_mut().set_keymap(km);
    let res = if hints_keys::takes_key(wm.active_pane(), key) {
        hints_keys::handle_wm_key(wm, key)
    } else {
        let pane = wm.hints_pane_id();
        wm.active_pane_mut().hints_mode_mut().requested = false;
        // An API caller's commands go to the window manager, whose `apply` holds the write gate.
        // Collect and take around this one call: it cannot move focus, so no pane stays collecting.
        let marked = key.code == KeyCode::Enter && wm.active_pane().prompt().is_api_typed();
        let api = wm.is_api_origin() || marked;
        wm.active_pane_mut().collect_commands(api);
        let mut res = handle_key_event(wm.active_pane_mut(), key);
        for cmd in wm.active_pane_mut().take_commands() {
            match wm.run_api_typed(marked, |wm| wm.apply(cmd)) {
                Ok(AppAction::Quit) => res = Ok(AppAction::Quit),
                Ok(_) => {}
                Err(e) => res = Err(e),
            }
        }
        wm.settle_key_hints(pane);
        res
    };
    wm.sync_clipboard_records();
    if matches!(res, Ok(AppAction::Quit)) && wm.hold_for_quit_confirm(crate::wm::QuitIntent::Quit) {
        return Ok(AppAction::Handled);
    }
    res
}

/// Runs a command from a pane-level key, unless the window manager is collecting it for `apply`.
/// Returns `true` when the application should quit.
fn run_pane_command(pane: &mut CompositePane, cmd: Action) -> bool {
    pane.hand_over_command(cmd).is_some_and(|cmd| execute_colon_command(pane, cmd))
}

/// Handles `Enter` submissions on the active `WindowManager` pane (in-prompt `:colon` commands and broadcast mode).
fn handle_wm_enter_submission(
    wm: &mut WindowManager,
    key: KeyEvent,
) -> Result<Option<AppAction>> {
    if key.code == KeyCode::Enter
        && !key.modifiers.contains(KeyModifiers::SHIFT)
        && !key.modifiers.contains(KeyModifiers::ALT)
        && wm.active_pane().effective_routing_mode() == InputRoutingMode::CommandPrompt
        && !wm.active_pane().prompt().fuzzy_search.active
        && !wm.active_pane().copy_mode().active
        && !wm.active_pane().hints_mode().active
        && wm.active_pane().pending_unsafe_paste().is_none()
    {
        if wm.active_pane().is_page_holding() && wm.active_pane().prompt().input.is_empty() {
            return Ok(Some(wm.apply(Action::ScrollPageAdvance)?));
        }
        let text = wm.active_pane().prompt().text();
        let marked = wm.active_pane().prompt().is_api_typed();
        if let Some(cmd_res) = parse_colon_command(&text) {
            let _ = wm.active_pane_mut().prompt_mut().take_submission();
            return match cmd_res {
                Ok(action) => Ok(Some(wm.run_api_typed(marked, |wm| wm.apply(action))?)),
                Err(err) => {
                    wm.active_pane_mut().set_status_message(Some(err));
                    Ok(Some(AppAction::Handled))
                }
            };
        }

        // Broadcast fans out over workspace panes; the quick terminal is an overlay and submits to itself.
        if wm.is_broadcast_input() && !wm.is_quick_terminal_visible() && !wm.active_pane().is_read_only() {
            let submitted = wm.active_pane_mut().prompt_mut().take_submission();
            let sent = wm.run_api_typed(marked, |wm| wm.broadcast_command(&submitted));
            if marked && let Err(why) = &sent {
                wm.show_api_typed_refusal(&why.to_string());
                return Ok(Some(AppAction::Handled));
            }
            sent?;
            return Ok(Some(AppAction::Handled));
        }
    }
    Ok(None)
}

/// Handles single-pane function keys (`F3` Hints) and Alt-chord shortcuts in `CommandPrompt` mode.
fn handle_pane_alt_or_fkey_shortcut(
    pane: &mut CompositePane,
    key: KeyEvent,
) -> Result<Option<AppAction>> {
    if key.modifiers.contains(KeyModifiers::ALT) {
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        match key.code {
            KeyCode::Char('a') | KeyCode::Char('A') => {
                pane.prompt_mut().select_all();
                pane.set_status_message(Some("Selected all prompt text".to_string()));
                return Ok(Some(AppAction::Handled));
            }
            KeyCode::Char('b') | KeyCode::Char('B') => {
                if !pane.prompt().input.is_empty() {
                    if shift || key.code == KeyCode::Char('B') {
                        pane.prompt_mut().select_word_left();
                    } else {
                        pane.prompt_mut().move_word_left();
                    }
                } else {
                    let _ = run_pane_command(pane, Action::PromptBottom);
                }
                return Ok(Some(AppAction::Handled));
            }
            KeyCode::Char('f') | KeyCode::Char('F') => {
                if !pane.prompt().input.is_empty() {
                    if shift || key.code == KeyCode::Char('F') {
                        pane.prompt_mut().select_word_right();
                    } else {
                        pane.prompt_mut().move_word_right();
                    }
                } else {
                    let _ = run_pane_command(pane, Action::HintsToggle);
                }
                return Ok(Some(AppAction::Handled));
            }
            KeyCode::Char('d') | KeyCode::Char('D') | KeyCode::Delete => {
                pane.prompt_mut().kill_next_word();
                return Ok(Some(AppAction::Handled));
            }
            KeyCode::Backspace => {
                pane.prompt_mut().kill_prev_word();
                return Ok(Some(AppAction::Handled));
            }
            KeyCode::Left => {
                if shift {
                    pane.prompt_mut().select_word_left();
                } else {
                    pane.prompt_mut().move_word_left();
                }
                return Ok(Some(AppAction::Handled));
            }
            KeyCode::Right => {
                if shift {
                    pane.prompt_mut().select_word_right();
                } else {
                    pane.prompt_mut().move_word_right();
                }
                return Ok(Some(AppAction::Handled));
            }
            KeyCode::Enter => {
                pane.prompt_mut().insert_newline();
                return Ok(Some(AppAction::Handled));
            }
            _ => {}
        }
    }

    if pane.scroll_mode() == crate::pane::PaneScrollMode::BlockPage
        && (pane.is_page_holding() || pane.is_holding_inspected())
    {
        match (key.modifiers, key.code) {
            (KeyModifiers::NONE, KeyCode::F(7)) | (KeyModifiers::ALT, KeyCode::PageUp) => {
                let _ = pane.scroll_page_back();
                return Ok(Some(AppAction::Handled));
            }
            (KeyModifiers::NONE, KeyCode::F(8)) | (KeyModifiers::ALT, KeyCode::PageDown) => {
                let _ = pane.scroll_page_advance();
                return Ok(Some(AppAction::Handled));
            }
            _ => {}
        }
    }

    if let Some(action) = pane.keymap().pane_action(key) {
        let _ = run_pane_command(pane, action);
        return Ok(Some(AppAction::Handled));
    }

    Ok(None)
}

#[cfg(test)]
mod containment_tests;
#[cfg(test)]
mod tests;
