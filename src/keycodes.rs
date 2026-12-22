//! A broad, Oryx-style catalog of assignable keycodes, grouped by category,
//! for the key picker. Layer entries use `{n}` as a placeholder for a layer
//! number the UI fills in (e.g. `MO({n})` → `MO(2)`).

#[derive(Clone, Copy)]
pub struct KeyDef {
    pub code: &'static str,
    pub label: &'static str,
    aliases: &'static [&'static str],
}

impl KeyDef {
    /// The picker supplies a lower-case query. Also accept "capslock" and "capsword".
    pub fn matches_query(&self, query: &str) -> bool {
        let label = self.label.to_lowercase();
        label.contains(query)
            || self.code.to_lowercase().contains(query)
            || self
                .aliases
                .iter()
                .any(|alias| alias.to_ascii_lowercase().contains(query))
            || label.replace(' ', "").contains(query)
    }
}

pub fn is_caps_word(code: &str) -> bool {
    matches!(code, "CW_TOGG" | "QK_CAPS_WORD_TOGGLE")
}

pub struct Category {
    pub name: &'static str,
    /// Entries whose `code` contains `{n}` need a layer number from the UI.
    pub templated: bool,
    pub keys: &'static [KeyDef],
}

macro_rules! k {
    ($code:literal, $label:literal $(, $alias:literal)*) => {
        KeyDef {
            code: $code,
            label: $label,
            aliases: &[$($alias),*],
        }
    };
}

/// Resolve a stored binding without changing its spelling in the user's draft.
/// Match codes, not display labels (e.g. top-row and numpad digits look alike).
pub fn find_binding(code: &str) -> Option<(usize, &'static KeyDef, Option<u8>)> {
    for (index, category) in CATALOG.iter().enumerate() {
        for key in category.keys {
            if key.code == code || key.aliases.contains(&code) {
                return Some((index, key, None));
            }
            if let Some((prefix, suffix)) = key.code.split_once("{n}") {
                if let Some(layer) = code
                    .strip_prefix(prefix)
                    .and_then(|rest| rest.strip_suffix(suffix))
                    .and_then(|n| n.parse::<u8>().ok())
                {
                    return Some((index, key, Some(layer)));
                }
            }
        }
    }
    None
}

pub const CATALOG: &[Category] = &[
    Category {
        name: "Letters",
        templated: false,
        keys: &[
            k!("KC_A", "A"),
            k!("KC_B", "B"),
            k!("KC_C", "C"),
            k!("KC_D", "D"),
            k!("KC_E", "E"),
            k!("KC_F", "F"),
            k!("KC_G", "G"),
            k!("KC_H", "H"),
            k!("KC_I", "I"),
            k!("KC_J", "J"),
            k!("KC_K", "K"),
            k!("KC_L", "L"),
            k!("KC_M", "M"),
            k!("KC_N", "N"),
            k!("KC_O", "O"),
            k!("KC_P", "P"),
            k!("KC_Q", "Q"),
            k!("KC_R", "R"),
            k!("KC_S", "S"),
            k!("KC_T", "T"),
            k!("KC_U", "U"),
            k!("KC_V", "V"),
            k!("KC_W", "W"),
            k!("KC_X", "X"),
            k!("KC_Y", "Y"),
            k!("KC_Z", "Z"),
        ],
    },
    Category {
        name: "Numbers",
        templated: false,
        keys: &[
            k!("KC_1", "1"),
            k!("KC_2", "2"),
            k!("KC_3", "3"),
            k!("KC_4", "4"),
            k!("KC_5", "5"),
            k!("KC_6", "6"),
            k!("KC_7", "7"),
            k!("KC_8", "8"),
            k!("KC_9", "9"),
            k!("KC_0", "0"),
        ],
    },
    Category {
        name: "Symbols",
        templated: false,
        keys: &[
            k!("KC_MINUS", "-", "KC_MINS"),
            k!("KC_EQUAL", "=", "KC_EQL"),
            k!("KC_LBRC", "[", "KC_LEFT_BRACKET"),
            k!("KC_RBRC", "]", "KC_RIGHT_BRACKET"),
            k!("KC_BSLS", "\\", "KC_BACKSLASH"),
            k!("KC_SCLN", ";", "KC_SEMICOLON"),
            k!("KC_QUOTE", "'", "KC_QUOT"),
            k!("KC_GRAVE", "`", "KC_GRV"),
            k!("KC_COMMA", ",", "KC_COMM"),
            k!("KC_DOT", "."),
            k!("KC_SLASH", "/", "KC_SLSH"),
            k!("KC_EXLM", "!"),
            k!("KC_AT", "@"),
            k!("KC_HASH", "#"),
            k!("KC_DLR", "$"),
            k!("KC_PERC", "%"),
            k!("KC_CIRC", "^"),
            k!("KC_AMPR", "&"),
            k!("KC_ASTR", "*"),
            k!("KC_LPRN", "("),
            k!("KC_RPRN", ")"),
            k!("KC_UNDS", "_"),
            k!("KC_PLUS", "+"),
            k!("KC_LCBR", "{"),
            k!("KC_RCBR", "}"),
            k!("KC_PIPE", "|"),
            k!("KC_COLN", ":"),
            k!("KC_DQUO", "\""),
            k!("KC_TILD", "~"),
            k!("KC_LABK", "<"),
            k!("KC_RABK", ">"),
            k!("KC_QUES", "?"),
        ],
    },
    Category {
        name: "Navigation",
        templated: false,
        keys: &[
            k!("KC_ESCAPE", "Esc", "KC_ESC"),
            k!("KC_TAB", "Tab"),
            k!("KC_SPACE", "Space", "KC_SPC"),
            k!("KC_ENTER", "Enter", "KC_ENT"),
            k!("KC_BSPC", "Bksp", "KC_BACKSPACE"),
            k!("KC_DELETE", "Del", "KC_DEL"),
            k!("KC_INSERT", "Ins", "KC_INS"),
            k!("KC_HOME", "Home"),
            k!("KC_END", "End"),
            k!("KC_PAGE_UP", "PgUp", "KC_PGUP"),
            k!("KC_PAGE_DOWN", "PgDn", "KC_PGDN"),
            k!("KC_LEFT", "←"),
            k!("KC_DOWN", "↓"),
            k!("KC_UP", "↑"),
            k!("KC_RIGHT", "→"),
            k!("KC_CAPS", "Caps Lock", "KC_CAPS_LOCK"),
            k!("CW_TOGG", "Caps Word", "QK_CAPS_WORD_TOGGLE"),
            k!("KC_PSCR", "PrtSc", "KC_PRINT_SCREEN"),
        ],
    },
    Category {
        name: "Editing",
        templated: false,
        keys: &[
            k!("KC_UNDO", "Undo"),
            k!("KC_AGAIN", "Redo"),
            k!("KC_CUT", "Cut"),
            k!("KC_COPY", "Copy"),
            k!("KC_PASTE", "Paste"),
            k!("KC_FIND", "Find"),
            k!("LCTL(KC_A)", "Select all"),
            k!("LCTL(KC_S)", "Save"),
            k!("LGUI(KC_X)", "⌘X", "KC_MAC_CUT"),
            k!("LGUI(KC_C)", "⌘C", "KC_MAC_COPY"),
            k!("LGUI(KC_V)", "⌘V", "KC_MAC_PASTE"),
            k!("LGUI(KC_Z)", "⌘Z"),
            k!("LGUI(KC_SPACE)", "Spotlight", "LGUI(KC_SPC)"),
            k!("LALT(KC_TAB)", "⌥Tab"),
            k!("LGUI(KC_TAB)", "⌘Tab"),
        ],
    },
    Category {
        name: "Function",
        templated: false,
        keys: &[
            k!("KC_F1", "F1"),
            k!("KC_F2", "F2"),
            k!("KC_F3", "F3"),
            k!("KC_F4", "F4"),
            k!("KC_F5", "F5"),
            k!("KC_F6", "F6"),
            k!("KC_F7", "F7"),
            k!("KC_F8", "F8"),
            k!("KC_F9", "F9"),
            k!("KC_F10", "F10"),
            k!("KC_F11", "F11"),
            k!("KC_F12", "F12"),
            k!("KC_F13", "F13"),
            k!("KC_F14", "F14"),
            k!("KC_F15", "F15"),
            k!("KC_F16", "F16"),
        ],
    },
    Category {
        name: "Media & System",
        templated: false,
        keys: &[
            k!("KC_MPLY", "Play/Pause", "KC_MEDIA_PLAY_PAUSE"),
            k!("KC_MNXT", "Next", "KC_MEDIA_NEXT_TRACK"),
            k!("KC_MPRV", "Prev", "KC_MEDIA_PREV_TRACK"),
            k!("KC_MSTP", "Stop", "KC_MEDIA_STOP"),
            k!("KC_MUTE", "Mute", "KC_AUDIO_MUTE"),
            k!("KC_VOLU", "Vol +", "KC_AUDIO_VOL_UP"),
            k!("KC_VOLD", "Vol -", "KC_AUDIO_VOL_DOWN"),
            k!("KC_BRIU", "Bright +", "KC_BRIGHTNESS_UP"),
            k!("KC_BRID", "Bright -", "KC_BRIGHTNESS_DOWN"),
            k!("KC_PWR", "Power"),
            k!("KC_SLEP", "Sleep"),
            k!("KC_WAKE", "Wake"),
            k!("QK_BOOT", "Bootloader"),
            k!("EE_CLR", "Clear EEPROM"),
            k!("QK_RBT", "Reboot"),
        ],
    },
    Category {
        // The point of "mouse-free control": drive the pointer from the board.
        name: "Mouse",
        templated: false,
        keys: &[
            k!("KC_MS_U", "Move ↑"),
            k!("KC_MS_D", "Move ↓"),
            k!("KC_MS_L", "Move ←"),
            k!("KC_MS_R", "Move →"),
            k!("KC_BTN1", "Left click", "KC_MS_BTN1"),
            k!("KC_BTN2", "Right click", "KC_MS_BTN2"),
            k!("KC_BTN3", "Middle click", "KC_MS_BTN3"),
            k!("KC_BTN4", "Button 4", "KC_MS_BTN4"),
            k!("KC_BTN5", "Button 5", "KC_MS_BTN5"),
            k!("KC_WH_U", "Wheel ↑"),
            k!("KC_WH_D", "Wheel ↓"),
            k!("KC_WH_L", "Wheel ←"),
            k!("KC_WH_R", "Wheel →"),
            k!("KC_ACL0", "Slow"),
            k!("KC_ACL1", "Medium"),
            k!("KC_ACL2", "Fast"),
        ],
    },
    Category {
        name: "Modifiers",
        templated: false,
        keys: &[
            k!("KC_LCTL", "L Ctrl", "KC_LEFT_CTRL", "KC_LCTRL"),
            k!("KC_LSFT", "L Shift", "KC_LEFT_SHIFT", "KC_LSHIFT"),
            k!("KC_LALT", "L Alt/Opt", "KC_LEFT_ALT"),
            k!("KC_LGUI", "L Cmd/Win", "KC_LEFT_GUI", "KC_LCMD"),
            k!("KC_RCTL", "R Ctrl", "KC_RIGHT_CTRL", "KC_RCTRL"),
            k!("KC_RSFT", "R Shift", "KC_RIGHT_SHIFT", "KC_RSHIFT"),
            k!("KC_RALT", "R Alt/Opt", "KC_RIGHT_ALT"),
            k!("KC_RGUI", "R Cmd/Win", "KC_RIGHT_GUI", "KC_RCMD"),
            k!("KC_HYPR", "Hyper"),
            k!("KC_MEH", "Meh"),
            k!("OSM(MOD_LSFT)", "One-shot Shift"),
            k!("OSM(MOD_LGUI)", "One-shot Cmd"),
        ],
    },
    Category {
        name: "Layers",
        templated: true,
        keys: &[
            k!("MO({n})", "Momentary L{n}"),
            k!("TO({n})", "Switch to L{n}"),
            k!("TG({n})", "Toggle L{n}"),
            k!("TT({n})", "Tap-toggle L{n}"),
            k!("OSL({n})", "One-shot L{n}"),
            k!("DF({n})", "Default L{n}"),
            k!("LT({n},KC_SPC)", "L{n}/Space (hold)"),
            k!("LT({n},KC_ENT)", "L{n}/Enter (hold)"),
        ],
    },
    Category {
        name: "Lighting (RGB)",
        templated: false,
        keys: &[
            k!("RGB_TOG", "Toggle RGB"),
            k!("RGB_MOD", "Next mode", "RGB_MODE_FORWARD"),
            k!("RGB_RMOD", "Prev mode", "RGB_MODE_REVERSE"),
            k!("RGB_HUI", "Hue +"),
            k!("RGB_HUD", "Hue -"),
            k!("RGB_SAI", "Sat +"),
            k!("RGB_SAD", "Sat -"),
            k!("RGB_VAI", "Bright +"),
            k!("RGB_VAD", "Bright -"),
            k!("RGB_SPI", "Speed +"),
            k!("RGB_SPD", "Speed -"),
            k!("RGB_SLD", "Solid"),
            k!("TOGGLE_LAYER_COLOR", "Toggle layer colors"),
            k!("LED_LEVEL", "LED level"),
        ],
    },
    Category {
        name: "Numpad",
        templated: false,
        keys: &[
            k!("KC_P1", "1", "KC_KP_1"),
            k!("KC_P2", "2", "KC_KP_2"),
            k!("KC_P3", "3", "KC_KP_3"),
            k!("KC_P4", "4", "KC_KP_4"),
            k!("KC_P5", "5", "KC_KP_5"),
            k!("KC_P6", "6", "KC_KP_6"),
            k!("KC_P7", "7", "KC_KP_7"),
            k!("KC_P8", "8", "KC_KP_8"),
            k!("KC_P9", "9", "KC_KP_9"),
            k!("KC_P0", "0", "KC_KP_0"),
            k!("KC_PDOT", "."),
            k!("KC_PPLS", "+"),
            k!("KC_PMNS", "-"),
            k!("KC_PAST", "*"),
            k!("KC_PSLS", "/"),
            k!("KC_PENT", "Enter"),
            k!("KC_PEQL", "="),
            k!("KC_NUM", "Num Lock"),
        ],
    },
    Category {
        name: "Special",
        templated: false,
        keys: &[
            k!("KC_TRNS", "▽ Transparent", "KC_TRANSPARENT"),
            k!("KC_NO", "✗ Disabled"),
        ],
    },
];

/// Whether a keycode drives mouse movement/buttons/wheel (needs MOUSEKEY).
pub fn needs_mousekey(code: &str) -> bool {
    const P: &[&str] = &["KC_MS_", "KC_BTN", "KC_WH_", "KC_ACL"];
    P.iter().any(|p| code.contains(p))
}

/// Whether a keycode is a consumer/system control (needs EXTRAKEY).
pub fn needs_extrakey(code: &str) -> bool {
    const P: &[&str] = &[
        "KC_MPLY", "KC_MNXT", "KC_MPRV", "KC_MSTP", "KC_MUTE", "KC_VOL", "KC_BRIU", "KC_BRID",
        "KC_MSEL", "KC_PWR", "KC_SLEP", "KC_WAKE",
    ];
    P.iter().any(|p| code.contains(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picker_finds_catalog_codes_aliases_and_layer_targets() {
        for (index, cat) in CATALOG.iter().enumerate() {
            for key in cat.keys {
                let code = key.code.replace("{n}", "12");
                for spelling in std::iter::once(code.as_str()).chain(key.aliases.iter().copied()) {
                    let (found, entry, layer) = find_binding(spelling).unwrap();
                    assert_eq!((found, entry.code), (index, key.code), "{spelling}");
                    assert_eq!(layer, cat.templated.then_some(12));
                }
            }
        }
        assert!(find_binding("LT(2,KC_X)").is_none());
        assert!(find_binding("MY_KEY").is_none());
    }

    #[test]
    fn feature_detection() {
        assert!(needs_mousekey("KC_MS_U"));
        assert!(needs_mousekey("KC_BTN1"));
        assert!(!needs_mousekey("KC_A"));
        assert!(needs_extrakey("KC_VOLU"));
        assert!(needs_extrakey("KC_MPLY"));
        assert!(!needs_extrakey("KC_A"));
    }

    #[test]
    fn catalog_is_broad() {
        let total: usize = CATALOG.iter().map(|c| c.keys.len()).sum();
        assert!(total > 150, "expected a rich catalog, got {total}");
    }
}
