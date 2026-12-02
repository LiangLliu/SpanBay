//! Semantic icon registry isolating `gpui_kit::assets::IconName` inside `src/ui/`.

use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Sizable as _, Size};
use gpui_kit::{Div, ObjectFit, ParentElement as _, Styled as _, StyledImage as _, div, img, px};

use super::assets::APP_ICON_PATH;

/// Semantic icons used across SpanBay views.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UiIcon {
    Send,
    Server,
    Workflow,
    History,
    Layers,
    Chat,
    Cpu,
    Usage,
    Settings,
    Search,
    Folder,
    FolderOpen,
    FileCode,
    FileDiff,
    FileText,
    Plus,
    Trash,
    Play,
    Stop,
    Refresh,
    Copy,
    Check,
    Close,
    ChevronLeft,
    ChevronRight,
    ChevronDown,
    ChevronUp,
    PanelLeft,
    Globe,
    Key,
    Shield,
    ShieldAlert,
    ShieldCheck,
    Terminal,
    Sun,
    Moon,
    Sparkles,
    Bot,
    Brain,
    Download,
    Upload,
    Warning,
    Cookie,
    Certificate,
    Activity,
    Sliders,
    Zap,
    Branch,
    Eye,
    EyeOff,
    ArrowLeft,
    ArrowUp,
    Archive,
    Pin,
    PinOff,
    ListChecks,
    ListTodo,
    Pencil,
    RotateCcw,
    Ellipsis,
    ExternalLink,
    MessageSquarePlus,
    CircleCheck,
    CircleAlert,
    Diamond,
    Triangle,
    Plug,
}

impl UiIcon {
    #[must_use]
    const fn to_asset(self) -> IconName {
        match self {
            Self::Send => IconName::Send,
            Self::Server => IconName::Server,
            Self::Workflow => IconName::Workflow,
            Self::History => IconName::Clock,
            Self::Layers => IconName::Layers,
            Self::Chat => IconName::MessageSquare,
            Self::Cpu => IconName::Cpu,
            Self::Usage => IconName::ChartBar,
            Self::Settings => IconName::Settings,
            Self::Search => IconName::Search,
            Self::Folder => IconName::Folder,
            Self::FolderOpen => IconName::FolderOpen,
            Self::FileCode => IconName::FileCode,
            Self::FileDiff => IconName::FileDiff,
            Self::FileText => IconName::FileText,
            Self::Plus => IconName::Plus,
            Self::Trash => IconName::Trash,
            Self::Play => IconName::Play,
            Self::Stop => IconName::Square,
            Self::Refresh => IconName::RefreshCw,
            Self::Copy => IconName::Copy,
            Self::Check => IconName::Check,
            Self::Close => IconName::X,
            Self::ChevronLeft => IconName::ChevronLeft,
            Self::ChevronRight => IconName::ChevronRight,
            Self::ChevronDown => IconName::ChevronDown,
            Self::ChevronUp => IconName::ChevronUp,
            Self::PanelLeft => IconName::PanelLeft,
            Self::Globe => IconName::Globe,
            Self::Key => IconName::KeyRound,
            Self::Shield => IconName::Shield,
            Self::ShieldAlert => IconName::ShieldAlert,
            Self::ShieldCheck => IconName::ShieldCheck,
            Self::Terminal => IconName::Terminal,
            Self::Sun => IconName::Sun,
            Self::Moon => IconName::Moon,
            Self::Sparkles => IconName::Sparkles,
            Self::Bot => IconName::Bot,
            Self::Brain => IconName::Brain,
            Self::Download => IconName::Download,
            Self::Upload => IconName::Upload,
            Self::Warning => IconName::TriangleAlert,
            Self::Cookie => IconName::Cookie,
            Self::Certificate => IconName::FileCheck,
            Self::Activity => IconName::Activity,
            Self::Sliders => IconName::SlidersHorizontal,
            Self::Zap => IconName::Zap,
            Self::Branch => IconName::GitBranch,
            Self::Eye => IconName::Eye,
            Self::EyeOff => IconName::EyeOff,
            Self::ArrowLeft => IconName::ArrowLeft,
            Self::ArrowUp => IconName::ArrowUp,
            Self::Archive => IconName::Archive,
            Self::Pin => IconName::Pin,
            Self::PinOff => IconName::PinOff,
            Self::ListChecks => IconName::ListChecks,
            Self::ListTodo => IconName::ListTodo,
            Self::Pencil => IconName::Pencil,
            Self::RotateCcw => IconName::RotateCcw,
            Self::Ellipsis => IconName::Ellipsis,
            Self::ExternalLink => IconName::ExternalLink,
            Self::MessageSquarePlus => IconName::MessageSquarePlus,
            Self::CircleCheck => IconName::CircleCheck,
            Self::CircleAlert => IconName::CircleAlert,
            Self::Diamond => IconName::Diamond,
            Self::Triangle => IconName::Triangle,
            Self::Plug => IconName::Plug,
        }
    }
}

/// Renders a standard 14px semantic icon.
#[must_use]
pub fn icon(glyph: UiIcon) -> Icon {
    Icon::from(glyph.to_asset()).small()
}

/// Renders a compact 12px semantic icon (toolbars, badges, inline metadata).
#[must_use]
pub fn icon_xs(glyph: UiIcon) -> Icon {
    Icon::from(glyph.to_asset()).xsmall()
}

/// Renders a semantic icon at an explicit component size.
#[must_use]
pub(super) fn icon_sized(glyph: UiIcon, size: Size) -> Icon {
    Icon::from(glyph.to_asset()).with_size(size)
}

/// Renders a semantic icon at an explicit pixel size.
#[must_use]
pub fn icon_px(glyph: UiIcon, size_px: f32) -> Icon {
    Icon::from(glyph.to_asset()).with_size(Size::Size(px(size_px)))
}

/// Renders the official full-color SpanBay application icon (`assets/icons/128x128@2x.png`).
#[must_use]
pub fn app_icon(size_px: f32) -> Div {
    div()
        .size(px(size_px))
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .child(
            img(APP_ICON_PATH)
                .size(px(size_px))
                .object_fit(ObjectFit::Contain),
        )
}
