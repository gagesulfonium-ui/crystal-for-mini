//! Chinese / English UI strings for **crystal for mini**.
//!
//! `t(lang, zh, en)` is the single translation primitive: every visible string
//! supplies both languages next to each other, which keeps the two locales in
//! sync and makes missing translations impossible to compile silently.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    Zh,
    En,
}

impl Lang {
    pub fn toggle(self) -> Self {
        match self {
            Lang::Zh => Lang::En,
            Lang::En => Lang::Zh,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Lang::Zh => "zh",
            Lang::En => "en",
        }
    }

    pub fn from_code(code: &str) -> Lang {
        let c = code.trim().to_ascii_lowercase();
        if c == "en" || c == "english" {
            Lang::En
        } else {
            Lang::Zh
        }
    }

    /// Name of the *other* language, shown on the toggle button.
    pub fn other_label(self) -> &'static str {
        match self {
            Lang::Zh => "English",
            Lang::En => "中文",
        }
    }

    pub fn other_code(self) -> &'static str {
        match self {
            Lang::Zh => "EN",
            Lang::En => "中",
        }
    }
}

/// Picks the string for `lang`.
#[inline]
pub fn t<'a>(lang: Lang, zh: &'a str, en: &'a str) -> &'a str {
    match lang {
        Lang::Zh => zh,
        Lang::En => en,
    }
}

pub fn yes_no(lang: Lang, value: bool) -> &'static str {
    match (lang, value) {
        (Lang::Zh, true) => "是",
        (Lang::Zh, false) => "否",
        (Lang::En, true) => "Yes",
        (Lang::En, false) => "No",
    }
}

/// Keyboard shortcut reference shown in the Settings panel and the F1 help
/// window: (keys, Chinese, English).
pub const SHORTCUTS: &[(&str, &str, &str)] = &[
    ("R / F", "适应视图", "Fit to view"),
    ("Home", "重置视角", "Reset view"),
    (
        "1–6",
        "沿 +a / −a / +b / −b / +c / −c 观察",
        "View along +a / −a / +b / −b / +c / −c",
    ),
    ("0", "等轴测视图", "Isometric view"),
    (
        "T",
        "切换显示样式（球棍 / 空间填充 / 多面体）",
        "Cycle display style (ball & stick / space filling / polyhedra)",
    ),
    ("P", "透视 / 正交投影", "Perspective / orthographic"),
    ("B", "显示 / 隐藏化学键", "Toggle bonds"),
    ("C", "显示 / 隐藏晶胞", "Toggle unit cell"),
    ("H", "显示 / 隐藏原子标签", "Toggle atom labels"),
    ("G", "显示 / 隐藏图例", "Toggle legend"),
    ("L", "切换中文 / English", "Switch 中文 / English"),
    ("M", "测量模式", "Measurement mode"),
    ("F2", "编辑选中原子", "Edit selected atom"),
    ("Ctrl+E", "编辑晶胞参数", "Edit cell parameters"),
    ("Ctrl+Z", "撤销", "Undo"),
    ("Ctrl+Y", "重做", "Redo"),
    ("Ctrl+O", "打开结构文件", "Open structure file"),
    ("Ctrl+L", "打开晶体库", "Open crystal library"),
    ("F1", "帮助与快捷键", "Help & shortcuts"),
    (
        "Esc",
        "取消测量点 / 选择 / 关闭弹窗",
        "Cancel measurement point / selection / close popup",
    ),
    ("Tab", "折叠 / 展开侧边面板", "Collapse / expand side panel"),
    ("F11", "最大化窗口", "Maximise window"),
];
