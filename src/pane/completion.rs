use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// A single tab-completion candidate for the `FloatingCommandPrompt`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionCandidate {
    /// Short label displayed in the completion candidate ribbon (e.g. `Cargo.toml` or `src/`).
    pub display: String,
    /// Full replacement string for the token span `[token_start..token_end]` (e.g. `/dev/random ` or `src/`).
    pub replacement: String,
    /// Whether this candidate is a directory (ends with `/`, no trailing space).
    pub is_dir: bool,
}

/// Every `:command` name offered by the prompt's completion list.
pub fn colon_command_names() -> Vec<&'static str> {
    COLON_COMMANDS.iter().map(|(c, _)| *c).collect()
}

/// Every `:command` with its known sub-arguments (Tab completion table).
pub fn colon_command_table() -> &'static [(&'static str, &'static [&'static str])] {
    COLON_COMMANDS
}

/// Interactive Tab completion state attached to `FloatingPromptState`.
#[derive(Clone, Debug, Default)]
pub struct TabCompletionState {
    pub active: bool,
    pub token_start: usize,
    pub token_end: usize,
    pub original_prefix: String,
    pub candidates: Vec<CompletionCandidate>,
    pub selected: Option<usize>,
}

impl TabCompletionState {
    pub fn is_active(&self) -> bool {
        self.active && !self.candidates.is_empty()
    }

    pub fn clear(&mut self) {
        self.active = false;
        self.candidates.clear();
        self.selected = None;
    }
}

const SHELL_BUILTINS: &[&str] = &[
    "alias", "bg", "cd", "clear", "echo", "eval", "exec", "exit", "export", "false", "fg",
    "history", "jobs", "kill", "pwd", "read", "set", "source", "test", "true", "type", "unset",
    "which",
];

const COLON_COMMANDS: &[(&str, &[&str])] = &[
    (
        ":prompt",
        &[
            "top",
            "bottom",
            "fixed",
            "floating",
            "terminal",
            "mode",
            "split-top",
            "split-bottom",
            "split",
            "float ",
            "height ",
            "width ",
            "move up",
            "move down",
            "resize-height ",
            "resize-width ",
        ],
    ),
    (":focal", &["radius "]),
    (":mode", &["float", "fixed", "terminal", "cycle", "standard", "minimal", "zen"]),
    (":split", &["h", "v", "horizontal", "vertical"]),
    (":deck", &["next", "prev"]),
    (":arrange", &["grid", "columns", "rows", "main-side", "main-top", "stack-grid", "float-grid"]),
    (":auto-arrange", &[]),
    (
        ":browser",
        &["open ", "window ", "back", "forward", "reload", "stop", "focus", "zoom ", "close", "toggle"],
    ),
    (
        ":bcanvas",
        &["open ", "window ", "back", "forward", "reload", "stop", "focus", "zoom ", "close", "toggle"],
    ),
    (
        ":video",
        &["open ", "play", "pause", "toggle", "seek ", "volume ", "mute", "loop", "speed ", "close"],
    ),
    (
        ":vcanvas",
        &["open ", "play", "pause", "toggle", "seek ", "volume ", "mute", "loop", "speed ", "close"],
    ),
    (":focus", &["1", "2", "3", "4", "cycle", "cycle prev", "pane", "agents-list", "agents", "sessions", "clipboard", "traffic", "groups", "commands", "script", "fonts", "daemon", "hud", "drawer", "console"]),
    (":zoom", &[]),
    (":close", &[]),
    (
        ":layout",
        &[
            "cycle",
            "tiled",
            "stack",
            "stacked",
            "tabbed",
            "save ",
            "switch ",
            "default ",
            "autosave",
            "list",
            "next",
            "prev",
            "single",
            "dual-v",
            "dual-h",
            "main-side",
            "quad",
            "cascade",
        ],
    ),
    (
        ":profile",
        &[
            "list",
            "switch ",
            "save ",
            "default ",
            "autosave",
            "next",
            "prev",
            "delete ",
            "single",
            "dual-v",
            "dual-h",
            "main-side",
            "quad",
            "cascade",
        ],
    ),
    (":autosave", &["on", "off", "toggle"]),
    (":restore", &["status", "now ", "all", "pause", "resume"]),
    (":quake", &["show", "hide", "focus", "min", "restore", "size", "state", "cd", "cwds"]),
    (":guake", &[]),
    (":help", &[]),
    (":history", &["popup", "save", "on", "off", "runs", "max-files "]),
    (":hist", &["popup", "save", "on", "off", "runs", "max-files "]),
    (
        ":outline",
        &[
            "solid",
            "double",
            "rounded",
            "thick",
            "dotted",
            "dashed",
            "quadruple",
            "ascii",
            "window ",
            "prompt ",
        ],
    ),
    (
        ":border",
        &[
            "solid",
            "double",
            "rounded",
            "thick",
            "dotted",
            "dashed",
            "quadruple",
            "ascii",
        ],
    ),
    (":shadows", &["on", "off", "translucent", "tinted", "solid", "none"]),
    (
        ":theme",
        &[
            "turbo-blue",
            "turbo-cyan",
            "ibm-3278-green",
            "ibm-3279-amber",
            "ibm-mono",
            "cyberpunk-neon",
            "dracula",
            "gruvbox-dark",
            "nord",
            "catppuccin-mocha",
            "tokyo-night",
            "solarized-dark",
            "monokai-remastered",
            "tron-grid",
            "window ",
            "global ",
            "list",
            "browse ",
            "import ",
            "export ",
            "config",
        ],
    ),
    (
        ":window",
        &[
            "move ",
            "move --from ",
            "rename ",
            "close",
            "split",
            "cascade",
            "reset-geometry",
            "float",
            "float on",
            "float off",
            "unfloat",
            "select ",
            "select toggle ",
            "select all",
            "select none",
            "select clear",
            "select invert",
            "select range ",
            "bulk ",
            "bulk move ",
            "bulk close",
            "bulk close --force",
            "bulk rename-prefix ",
            "bulk tile",
            "bulk pin ",
            "undo",
            "menu",
            "show",
            "reset",
            "browse ",
            "theme ",
            "theme list",
            "theme browse ",
            "theme import ",
            "theme next",
            "theme prev",
            "theme reset",
            "theme turbo-blue",
            "theme turbo-cyan",
            "theme ibm-3278-green",
            "theme ibm-3279-amber",
            "theme ibm-mono",
            "theme cyberpunk-neon",
            "theme dracula",
            "theme solarized-dark",
            "theme gruvbox-dark",
            "theme tokyo-night",
            "theme catppuccin-mocha",
            "theme nord",
            "theme monokai-remastered",
            "theme tron-grid",
            "outline ",
            "outline double",
            "outline single",
            "outline rounded",
            "outline thick",
            "outline dotted",
            "outline dashed",
            "outline quadruple",
            "outline ascii",
            "outline next",
            "outline reset",
            "bold ",
            "bold on",
            "bold off",
            "bold toggle",
            "bold reset",
            "font-color ",
            "fg ",
            "bg ",
            "prompt-bg ",
            "prompt-color ",
            "cursor-color ",
            "frame-color ",
            "inactive-border ",
            "title-color ",
            "controls-color ",
            "status-color ",
            "badge-color ",
            "crosshair-color ",
            "shadow-color ",
        ],
    ),
    (
        ":win",
        &[
            "menu",
            "theme ",
            "theme list",
            "theme browse ",
            "outline ",
            "bold ",
            "font-color ",
            "cursor-color ",
            "frame-color ",
            "controls-color ",
            "status-color ",
            "reset",
        ],
    ),
    (
        ":pane-style",
        &[
            "menu",
            "theme ",
            "outline ",
            "bold ",
            "font-color ",
            "cursor-color ",
            "frame-color ",
            "controls-color ",
            "status-color ",
            "reset",
        ],
    ),
    (":itermcolors", &["list", "import ", "browse "]),
    (":browse", &[]),
    (":files", &[]),
    (":glyphs", &["unicode", "cp437", "nerd-font", "ascii"]),
    (
        ":appearance",
        &[
            "legacy",
            "obsidian",
            "midnight",
            "arctic",
            "liquid",
            "amber",
            "synthwave",
            "solarized",
            "tron",
            "list",
            "reset",
            "select ",
            "duplicate ",
            "modify ",
            "import ",
            "export ",
            "save",
        ],
    ),
    (
        ":pane",
        &[
            "rename ",
            "move ",
            "close",
            "split",
            "select ",
            "bulk ",
            "undo",
        ],
    ),
    (":title", &[]),
    (":kill-pane", &[]),
    (":tab", &["new", "next", "prev", "close", "rename ", "select "]),
    (":hosts", &["list", "connect ", "disconnect ", "reconnect ", "call ", "result "]),
    (":dispatch", &["list", "status ", "cancel ", "spawn ", "batch "]),
    (":swarm", &["status", "load ", "clear", "run", "spawn ", "verify ", "diff ", "merge ", "clean "]),
    (":context", &["set ", "get ", "list", "clear "]),
    (":coords", &["verbose", "compact", "daemon", "off", "locate ", "copy", "cycle"]),
    (":netmon", &[]),
    (
        ":groupview",
        &[
            "open", "close", "toggle", "focus", "pin", "unpin", "dock", "float", "mode tree", "select ", "step ", "page ",
            "first", "last", "expand", "collapse", "fold", "expand-all", "collapse-all", "activate", "show", "move",
            "resize", "rect", "size",
        ],
    ),
    (":groups", &[]),
    (
        ":traffic",
        &[
            "open", "close", "toggle", "pin", "unpin", "dock", "float", "group", "sort", "rate", "filter ",
            "clear-filter", "locality", "pause", "resume", "drill", "up", "show", "reset", "enable", "disable",
            "classify", "oia", "scale", "move", "resize", "rect", "size",
        ],
    ),
    (":tabnew", &[]),
    (":new", &[]),
    (":new-window", &[]),
    (":tabnext", &[]),
    (":tabprev", &[]),
    (":tabclose", &[]),
    (":get", &[]),
    (":set", &[]),
    (":config", &["list", "save"]),
    (":state", &[]),
    (":panel", &["scale"]),
    (":chrome", &["title", "ring"]),
    (":drag", &["zones"]),
    (":cycles", &["on", "off"]),
    (":aero", &[]),
    (":asciinema", &[]),
    (":bcast", &[]),
    (":bell", &[]),
    (":block-select", &[]),
    (":blockselect", &[]),
    (":box-select", &[]),
    (":buffers", &[]),
    (":clip", &[]),
    (
        ":clipboard",
        &[
            "open",
            "close",
            "toggle",
            "dismiss",
            "blur",
            "pin",
            "unpin",
            "dock",
            "float",
            "all",
            "session",
            "window",
            "pinned",
            "media",
            "filter ",
            "clear",
            "paste",
            "paste-image",
            "yank",
            "copy ",
            "pop",
            "pin-entry",
            "delete",
            "persist",
        ],
    ),
    (":clips", &[]),
    (":cmd", &[]),
    (
        ":commands",
        &[
            "open", "close", "toggle", "dismiss", "blur", "pin", "unpin", "dock", "float", "clear",
        ],
    ),
    (":exit!", &[]),
    (":exit-protection", &[]),
    (":exitguard", &[]),
    (":explorer", &[]),
    (":fields", &[]),
    (":filebrowser", &[]),
    (":fkey", &[]),
    (":fkeys", &["bilterm", "app", "auto", "status", "send "]),
    (":send", &["--alt ", "--hex ", "--meta"]),
    (":fleet", &[]),
    (":focus-light", &[]),
    (":frosted", &[]),
    (":function-keys", &[]),
    (":fzoom", &[]),
    (":glass", &[]),
    (":herdr", &[]),
    (":herdr-style", &[]),
    (":hint", &[]),
    (":inspect", &[]),
    (":iterm2colors", &[]),
    (":liquid-glass", &[]),
    (":liquidglass", &[]),
    (":magnify", &[]),
    (":master-control", &[]),
    (":menu", &["open"]),
    (":minimal", &[]),
    (":new-session", &[]),
    (":newsession", &[]),
    (":non-retro", &[]),
    (":nonretro", &[]),
    (":notify", &[]),
    (":pager", &[]),
    (":panefont", &[]),
    (":panels", &[]),
    (":profiles", &[]),
    (":prot", &[]),
    (":raise", &[]),
    (":readonly", &[]),
    (":rec", &[]),
    (":rect-select", &[]),
    (":rectselect", &[]),
    (":rename", &[]),
    (":rename-session", &[]),
    (":renamesession", &[]),
    (":respawn", &[]),
    (":resume", &[]),
    (":save", &[]),
    (":dim", &[]),
    (":scanlines", &[]),
    (":scrl", &[]),
    (":sel", &[]),
    (":session-rename", &[]),
    (":session-save", &[]),
    (":sessions", &["map"]),
    (":packing", &[]),
    (":shadow", &[]),
    (":sidebar", &[]),
    (":snazzy", &[]),
    (":spot", &[]),
    (":sshtmux", &[]),
    (":textsize", &[]),
    (":triggers", &[]),
    (":urls", &[]),
    (":ver", &[]),
    (":visual", &[]),
    (":visual-style", &[]),
    (":vsplit", &[]),
    (":winfont", &[]),
    (":winmove", &[]),
    (":winresize", &[]),
    (":workspace", &[]),
    (":yank-history", &[]),
    (":yank-ring", &[]),
    (":cursor", &[
        "block", "hollow", "underline", "underscore", "bar", "custom ", "blink", "solid",
        "rapid", "color ", "cursor-color ", "fg ", "window ", "global ", "green", "amber",
        "cyan", "yellow", "crimson", "magenta", "purple", "orange", "white", "theme", "reset", "list",
    ]),
    (":crosshair", &["on", "off", "full", "pane", "cycle"]),
    (":spotlight", &["circle", "ellipse", "pixel", "fuzzy", "full", "pane", "+", "-", "size ", "feather ", "off"]),
    (":focalzoom", &["1.25x", "1.5x", "2x", "3x", "circle", "ellipse", "fuzzy", "pixel", "+", "-", "grow", "shrink", "size ", "feather ", "off"]),
    (":lens", &["1.25x", "1.5x", "2x", "3x", "circle", "ellipse", "fuzzy", "pixel", "off"]),
    (":fkeybar", &["on", "off"]),
    (":search", &["next", "prev", "off", "prefill"]),
    (":find", &["next", "prev", "off", "agent", "session", "history", "dir"]),
    (":sem", &["resolve ", "explain "]),
    (":go", &[]),
    (":alias", &[]),
    (":find-focus", &[]),
    (":find-send", &[]),
    (":find-beep", &[]),
    (":find-flash", &[]),
    (":find-select", &[]),
    (":find-prefill", &[]),
    (":finder", &["kind ", "query ", "move ", "select ", "enter", "prefill", "unblock", "close"]),
    (
        ":copy",
        &[
            "rect",
            "block",
            "char",
            "line",
            "mode",
            "mouse",
            "mouse on",
            "mouse off",
            "mouse toggle",
            "search",
            "top",
            "bottom",
            "auto",
            "auto on",
            "auto off",
            "yank",
            "cut",
            "clear",
            "off",
        ],
    ),
    (
        ":rect",
        &[
            "select",
            "mode",
            "mode on",
            "mode off",
            "mode toggle",
            "copy",
            "yank",
            "cut",
            "prompt",
            "clear",
            "off",
        ],
    ),
    (
        ":select",
        &[
            "word",
            "line",
            "block",
            "rect",
            "char",
            "mode",
            "copy",
            "cut",
            "clear",
        ],
    ),
    (":links", &[]),
    (":url", &[]),
    (":inspector", &["on", "off", "toggle"]),
    (":hints", &["open", "insert"]),
    (":lock", &["on", "off", "toggle"]),
    (":broadcast", &["on", "off", "toggle"]),
    (":menubar", &["on", "off", "toggle"]),
    (
        ":session",
        &[
            "undo",
            "new ",
            "blank ",
            "rename ",
            "switch ",
            "next",
            "next all",
            "prev",
            "prev all",
            "save ",
            "restore ",
            "processes ",
            "processes on",
            "processes off",
            "cmd ",
            "cmd clear",
            "shell ",
            "cwd ",
            "relaunch",
            "info",
            "list",
            "tree",
            "move ",
            "reorder ",
            "kill",
            "on-empty ",
            "delete ",
            "branch ",
            "graft ",
            "detach-subtree ",
            "checkpoint",
        ],
    ),
    (
        ":mcp",
        &[
            "status",
            "tree",
            "float",
            "push",
            "attach ",
            "spawn ",
            "graft ",
            "detach-subtree ",
            "broadcast ",
            "freeze ",
            "thaw ",
            "derez ",
            "checkpoint",
            "shutdown --confirm",
        ],
    ),
    (
        ":agent",
        &[
            "name ",
            "send ",
            "broadcast ",
            "inbox",
            "ack ",
            "list",
            "enable on",
            "enable off",
            "enable",
            "queue list",
            "queue add ",
            "queue clear",
            "queue drop ",
            "approve",
            "deny",
            "guide",
            "guide all",
            "guide --print",
            "replay",
            "replay show",
            "replay close",
            "replay prev",
            "replay next",
            "replay first",
            "replay last",
        ],
    ),
    (":mail", &["status", "ack"]),
    (":agents", &["list", "hud", "hud open", "hud toggle", "hud close", "hud approve", "hud prompt", "hud diff", "hud zoom", "watchdog", "zoom", "toggle", "demo", "demo stop", "list open", "list close", "list toggle", "list dismiss", "list blur", "list select ", "list jump", "list zoom", "list pin", "list unpin", "list scale ", "list filter ", "list dock", "list float", "list move ", "list resize ", "list rect ", "list size ", "list scroll ", "close", "dismiss", "blur", "select ", "edge ", "enter", "move ", "resize ", "rect ", "size ", "max", "split ", "grab", "nudge ", "node-pin ", "node-unpin", "pin", "unpin", "scale ", "focus ", "line ", "copy", "scroll ", "follow", "fade ", "topology ", "filter "]),
    (":script", &["open", "close", "toggle", "run", "step", "reset", "record", "edit", "add ", "clear", "clear-log", "save ", "load ", "list", "pin", "dock", "up", "down", "left", "right", "select "]),
    (":studio", &["open", "close", "toggle", "run", "step", "reset", "record", "edit", "add ", "clear", "clear-log", "save ", "load ", "list", "pin", "dock", "up", "down", "left", "right", "select "]),
    (":detach", &[]),
    (":attach", &["default"]),
    (":exit-guard", &["guard", "respawn", "detach", "off"]),
    (":respawn-pane", &[]),
    (":drawer", &["toggle", "focus", "preview", "preview on", "preview off", "preview toggle", "preview commit", "preview auto", "preview row ", "preview pane ", "preview session ", "left", "right", "top", "bottom", "fixed", "autohide", "ondemand", "float", "push", "attention", "fold", "unfold", "fold-up", "enter", "activate", "raise", "next", "prev", "row ", "hover ", "scroll ", "widen ", "new-session", "new-pane", "rename ", "close-pane", "end ", "delete ", "drag-cancel", "expand all", "collapse all", "add window", "add pane", "menu", "menu close", "menu pick ", "comms", "comms-focus ", "style navigator", "style classic", "rows 1", "rows 2", "size ", "minimize", "maximize", "pin", "unpin", "scale ", "mode ", "edge "]),
    (":tray", &["list", "focus", "blur", "next", "prev", "first", "last", "toggle", "restore", "restore ", "restore all", "close", "close ", "move ", "minimize", "minimize others", "menu ", "menu close", "menu pick "]),
    (":peek", &["on", "off", "toggle", "commit", "auto", "row ", "pane ", "session "]),
    (":navigator", &["expand all", "collapse all", "add window", "add pane", "menu", "style navigator", "style classic"]),
    (":fontsize", &["+", "-", "reset", "14pt", "125%", "150%"]),
    (
        ":font",
        &[
            "ibm3270",
            "vga",
            "tek4014",
            "jetbrains",
            "firacode",
            "iosevka",
            "cascadia",
            "hack",
            "lazenby",
            "lazenby-liquid",
            "vt323",
            "google ",
            "scan",
            "custom ",
            "size ",
            "scale ",
            "bold",
            "italic",
            "double",
            "pane ",
            "all ",
            "list",
            "reset",
            "status",
        ],
    ),
    (
        ":fonts",
        &[
            "open", "close", "toggle", "dismiss", "blur", "pin", "unpin", "dock", "float",
            "apply", "all", "scan", "next", "prev", "first", "last",
        ],
    ),
    (":resize", &["left", "right", "up", "down", "+w", "-w", "+h", "-h", "reset"]),
    (":move", &["left", "right", "up", "down", "reset"]),
    (":cascade", &[]),
    (":equalize", &[]),
    (":tek", &["on", "off", "demo", "erase", "clear"]),
    (":canvas", &["hires", "res", "backend", "demo", "tek", "mode", "line", "circle", "bezier", "sprite", "step", "plot", "image", "pan", "zoom", "export", "encode", "clear", "status"]),
    (":record", &["start", "workspace", "pane", "stop"]),
    (":remote", &["list", "status", "add ", "exec ", "disconnect "]),
    (":ssh", &["list", "-p ", "user@host"]),
    (":ssh-tmux", &["list", "reconnect", "disconnect", "info", "prefill", "user@host"]),
    (":tmux", &["manager", "list", "refresh", "new-window", "split", "new-session", "attach", "detach", "kill-session", "kill-window", "rename-session", "rename-window", "select-window"]),
    (":modern", &["on", "off", "toggle"]),
    (":liquid", &["on", "off", "toggle"]),
    (":tron", &["on", "off", "toggle"]),
    (":style", &["classic", "snazzy", "glass", "both", "modern", "liquid", "tron", "cycle"]),
    (":scrollback", &["clear", "status"]),
    (":block", &["prev", "next"]),
    (":yank", &[]),
    (":paste", &["image", "raw-ctrl-v"]),
    (":clear", &[]),
    (":repaint", &[]),
    (":redraw", &[]),
    (":raw", &[]),
    (
        ":palette",
        &[
            "open", "close", "toggle", "dismiss", "blur", "pin", "unpin", "dock", "float", "clear",
        ],
    ),
    (":version", &["on", "off", "toggle", "info"]),
    (":crt", &["on", "off"]),
    (":scroll", &["smooth", "page", "instant", "toggle", "next", "prev"]),
    (":more", &[]),
    (":trigger", &["add ", "clear"]),
    (":notifications", &["clear"]),
    (":wall", &["open", "close", "toggle", "dismiss", "pin", "unpin", "dock", "float", "history", "search ", "cancel ", "retry ", "resend ", "delete ", "clear", "send ", "--agents ", "--terminals ", "--session "]),
    (":web", &["status", "open", "external ", "port ", "stop"]),
    (":open-url", &[]),
    (":open-path", &[]),
    (":link-menu", &["next", "prev", "pick", "close", "copy"]),
    (":url-menu", &["next", "prev", "pick", "close", "copy"]),
    (":edit", &[]),
    (":scratch", &[]),
    (":compose", &["toggle", "open", "hide", "send", "submit", "history", "recall ", "forget ", "clear-history"]),
    (":artifact", &[]),
    (":board", &[]),
    (":editor", &["save", "saveas ", "wrap", "render", "check", "broadcast ", "preview", "find ", "findprev ", "undo", "redo", "goto ", "revert", "insert ", "text", "status", "close"]),
    (":dos", &["run", "setup", "doctor", "status", "remove", "reset", "snapshot", "restore "]),
    (":wmode", &["on", "off", "focus", "resize", "move"]),
    (":keys", &["list", "check", "explain ", "profile "]),
    (":daemon", &["list", "status", "start", "new", "stop", "switch", "prune", "host", "transfer", "restart"]),
    (":voice", &["toggle", "start", "stop", "cancel", "status", "provider "]),
    (":stt", &["toggle", "start", "stop", "cancel", "status", "provider "]),
    (":say", &["stop", "status", "voices", "--voice ", "--speed ", "--pitch ", "--wav "]),
    (":speak", &["stop", "status", "voices", "--voice ", "--speed ", "--pitch ", "--wav "]),
    (":tts", &["stop", "status", "voices", "--voice ", "--speed ", "--pitch ", "--wav "]),
    (":tool", &["register ", "unregister ", "list", "bind ", "unbind ", "status"]),
    (":director", &["open", "close", "toggle", "float", "unfloat", "move ", "size ", "status", "queue", "inspect ", "unblock ", "snooze ", "policy", "auto ", "history ", "rules "]),
    (":unblock", &["open", "close", "toggle", "status", "queue", "unblock ", "snooze "]),
    (":quit", &["--end"]),
    (":quit!", &[]),
    (":q", &[]),
    (":q!", &[]),
];

/// Computes sorted, deduplicated completion candidates for `line` at character offset `cursor_col`.
///
/// Returns `(token_start_char_idx, token_end_char_idx, candidates)`.
pub fn compute_completions(
    line: &str,
    cursor_col: usize,
    cwd: &Path,
) -> (usize, usize, Vec<CompletionCandidate>) {
    let chars: Vec<char> = line.chars().collect();
    let col = cursor_col.min(chars.len());
    let prefix_slice: String = chars[..col].iter().collect();

    // 1. Check for in-prompt :colon command completion
    let trimmed_start = prefix_slice.trim_start();
    if trimmed_start.starts_with(':') {
        let leading_ws = prefix_slice.chars().count() - trimmed_start.chars().count();
        if let Some(space_char_idx) = trimmed_start.chars().position(char::is_whitespace) {
            let cmd_name: String = trimmed_start.chars().take(space_char_idx).collect();
            let after_cmd: String = trimmed_start.chars().skip(space_char_idx).collect();
            let arg_trimmed = after_cmd.trim_start();
            let arg_ws = after_cmd.chars().count() - arg_trimmed.chars().count();
            let arg_start = leading_ws + space_char_idx + arg_ws;
            let mut out = Vec::new();
            for &(cmd, subargs) in COLON_COMMANDS {
                if cmd == cmd_name {
                    for &sub in subargs {
                        if sub.starts_with(arg_trimmed) {
                            out.push(CompletionCandidate {
                                display: sub.trim().to_string(),
                                replacement: sub.to_string(),
                                is_dir: sub.ends_with(' '),
                            });
                        }
                    }
                }
            }
            if matches!(cmd_name.as_str(), ":ssh" | ":ssh-tmux") {
                for host in crate::remote::discover_ssh_config_hosts() {
                    if host.starts_with(arg_trimmed)
                        && !out.iter().any(|c| c.display == host)
                    {
                        out.push(CompletionCandidate {
                            display: host.clone(),
                            replacement: host,
                            is_dir: false,
                        });
                    }
                }
            }
            if !out.is_empty()
                || (!arg_trimmed.contains('/')
                    && !arg_trimmed.starts_with('.')
                    && !arg_trimmed.starts_with('~')
                    && !matches!(
                        cmd_name.as_str(),
                        ":browse" | ":files" | ":itermcolors" | ":iterm2colors"
                    )
                    && !arg_trimmed.starts_with("import ")
                    && !arg_trimmed.starts_with("browse ")
                    && !arg_trimmed.starts_with("load ")
                    && !arg_trimmed.starts_with("custom "))
            {
                return (arg_start, col, out);
            }
        } else {
            let mut out = Vec::new();
            for &(cmd, subargs) in COLON_COMMANDS {
                if cmd.starts_with(trimmed_start) {
                    let suffix = if subargs.is_empty() { "" } else { " " };
                    out.push(CompletionCandidate {
                        display: cmd.to_string(),
                        replacement: format!("{cmd}{suffix}"),
                        is_dir: !subargs.is_empty(),
                    });
                }
            }
            return (leading_ws, col, out);
        }
    }

    // Find start of current shell token before `col`
    let mut token_start = col;
    while token_start > 0 {
        let prev = chars[token_start - 1];
        if prev.is_whitespace() || matches!(prev, '|' | ';' | '&' | '(' | ')') {
            break;
        }
        token_start -= 1;
    }

    let token: String = chars[token_start..col].iter().collect();

    // Determine whether this token is in command position (first token on line or after |, ;, &)
    let before_token: String = chars[..token_start].iter().collect();
    let before_trimmed = before_token.trim_end();
    let is_command_pos = before_trimmed.is_empty()
        || before_trimmed.ends_with('|')
        || before_trimmed.ends_with(';')
        || before_trimmed.ends_with('&');

    // 2. Environment variable completion ($VAR or ${VAR})
    if let Some(var_prefix) = token.strip_prefix("${") {
        let var_clean = var_prefix.strip_suffix('}').unwrap_or(var_prefix);
        let mut out = Vec::new();
        for (k, _) in std::env::vars() {
            if k.starts_with(var_clean) {
                out.push(CompletionCandidate {
                    display: format!("${{{k}}}"),
                    replacement: format!("${{{k}}}"),
                    is_dir: false,
                });
            }
        }
        out.sort_by(|a, b| a.display.cmp(&b.display));
        return (token_start, col, out);
    } else if let Some(var_prefix) = token.strip_prefix('$') {
        let mut out = Vec::new();
        for (k, _) in std::env::vars() {
            if k.starts_with(var_prefix) {
                out.push(CompletionCandidate {
                    display: format!("${k}"),
                    replacement: format!("${k}"),
                    is_dir: false,
                });
            }
        }
        out.sort_by(|a, b| a.display.cmp(&b.display));
        return (token_start, col, out);
    }

    // 3. Command position without path separators: complete builtins + $PATH executables + local dirs/files
    let looks_like_path =
        token.contains('/') || token.starts_with('.') || token.starts_with('~');
    if is_command_pos && !looks_like_path && !token.is_empty() {
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();

        for &b in SHELL_BUILTINS {
            if b.starts_with(&token) && seen.insert(b.to_string()) {
                out.push(CompletionCandidate {
                    display: b.to_string(),
                    replacement: format!("{b} "),
                    is_dir: false,
                });
            }
        }

        if let Some(path_os) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path_os) {
                if let Ok(entries) = std::fs::read_dir(dir) {
                    for entry in entries.flatten() {
                        if let Some(name) = entry.file_name().to_str()
                            && name.starts_with(&token) && seen.insert(name.to_string()) {
                                out.push(CompletionCandidate {
                                    display: name.to_string(),
                                    replacement: format!("{name} "),
                                    is_dir: false,
                                });
                            }
                    }
                }
            }
        }

        // Also include matching subdirectories/files in cwd
        for cand in complete_filesystem_path(&token, cwd) {
            if seen.insert(cand.display.clone()) {
                out.push(cand);
            }
        }

        out.sort_by(|a, b| a.display.cmp(&b.display));
        out.truncate(64);
        return (token_start, col, out);
    }

    // 4. Filesystem path completion
    let out = complete_filesystem_path(&token, cwd);
    (token_start, col, out)
}

fn complete_filesystem_path(token: &str, cwd: &Path) -> Vec<CompletionCandidate> {
    let home_dir = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from);

    let (dir_prefix_for_replacement, search_dir, file_prefix) = if token == "~" {
        if home_dir.is_some() {
            return vec![CompletionCandidate {
                display: "~/".to_string(),
                replacement: "~/".to_string(),
                is_dir: true,
            }];
        }
        (String::new(), cwd.to_path_buf(), token.to_string())
    } else if let Some(rest) = token.strip_prefix("~/") {
        let base = home_dir.unwrap_or_else(|| cwd.to_path_buf());
        split_dir_and_file_prefix("~/", &base, rest)
    } else if let Some(rest) = token.strip_prefix('/') {
        split_dir_and_file_prefix("/", Path::new("/"), rest)
    } else {
        split_dir_and_file_prefix("", cwd, token)
    };

    let show_hidden = file_prefix.starts_with('.');
    let Ok(read_dir) = std::fs::read_dir(&search_dir) else {
        return Vec::new();
    };

    let mut candidates = Vec::new();
    for entry in read_dir.flatten() {
        let file_name_os = entry.file_name();
        let Some(name) = file_name_os.to_str() else {
            continue;
        };
        if !show_hidden && name.starts_with('.') {
            continue;
        }
        if !name.starts_with(&file_prefix) {
            continue;
        }

        let is_dir = entry
            .file_type()
            .map(|ft| ft.is_dir())
            .unwrap_or_else(|_| entry.path().is_dir());

        let display = if is_dir {
            format!("{name}/")
        } else {
            name.to_string()
        };
        let replacement = if is_dir {
            format!("{dir_prefix_for_replacement}{name}/")
        } else {
            format!("{dir_prefix_for_replacement}{name}")
        };

        candidates.push(CompletionCandidate {
            display,
            replacement,
            is_dir,
        });
    }

    candidates.sort_by(|a, b| a.display.cmp(&b.display));
    candidates.truncate(64);
    candidates
}

fn split_dir_and_file_prefix(
    root_prefix: &str,
    base_dir: &Path,
    rel_token: &str,
) -> (String, PathBuf, String) {
    if let Some((dir_part, file_part)) = rel_token.rsplit_once('/') {
        let search_dir = if dir_part.is_empty() {
            base_dir.to_path_buf()
        } else {
            base_dir.join(dir_part)
        };
        let prefix = if dir_part.is_empty() {
            root_prefix.to_string()
        } else {
            format!("{root_prefix}{dir_part}/")
        };
        (prefix, search_dir, file_part.to_string())
    } else {
        (
            root_prefix.to_string(),
            base_dir.to_path_buf(),
            rel_token.to_string(),
        )
    }
}

/// Computes the longest common character prefix across candidate replacements.
pub fn longest_common_prefix(candidates: &[CompletionCandidate]) -> String {
    let Some(first) = candidates.first() else {
        return String::new();
    };
    let mut prefix_chars: Vec<char> = first.replacement.chars().collect();
    for cand in &candidates[1..] {
        let cand_chars: Vec<char> = cand.replacement.chars().collect();
        let common_len = prefix_chars
            .iter()
            .zip(cand_chars.iter())
            .take_while(|(a, b)| a == b)
            .count();
        prefix_chars.truncate(common_len);
        if prefix_chars.is_empty() {
            break;
        }
    }
    prefix_chars.into_iter().collect()
}
