//! Hover texts for the settings.

pub const AUTO_LAYOUT: &str = "Create a glow on every monitor that touches a captured \
    monitor, and keep it up to date when monitors are connected or moved.\n\
    Turn off to add and edit outputs by hand.";
pub const ZONE_PREVIEW: &str = "Draw frames over the captured monitors that show what is \
    sampled, with a legend of the colors. Red: the areas sampled for the glow of a monitor. \
    Amber: the four edges of the picture sampled for the glow on the black bars, with the \
    bars hatched and the area kept free for subtitles marked. Cyan: the picture, with the \
    size of the black bars in use.\n\
    The marks in the black bars are drawn only while the frames are hidden from screenshots \
    (the next setting): otherwise Auto would see them in the bars and lose the bars.";
pub const HIDE_FROM_CAPTURE: &str = "Keeps the glow out of screenshots and screen recordings. \
    Leave it on while a glowing monitor is also captured: otherwise the glow is sampled and \
    feeds back into itself.";
pub const HIDE_PREVIEW_FROM_CAPTURE: &str = "Keeps the frames of the sampled areas out of \
    screenshots and screen recordings, and out of SideGlow's own capture, where they would \
    be mistaken for part of the picture. Turn it off to show the frames in a screenshot; \
    the black bars are then not marked (the glow on them and the area kept free).";
pub const BLACK_BARS: &str = "Black bars around the picture, like the ones of a movie with a \
    different aspect ratio. The sampled areas stay inside the picture, so the neighbouring \
    monitors glow with its colors instead of black.\n\
    Off: the whole screen is the picture.\n\
    Auto: the bars are found by looking at a few lines of the screen. Bars that are not the \
    same on both sides (subtitles, a player's controls, a taskbar at the edge of the screen) \
    are not taken for bars, and a change \
    takes about a second. It is only checked while the screen changes, so a paused video is \
    not re-checked until something moves.\n\
    Manual: you set the bars.\n\
    Only the segments of a glow that face a bar are affected: they take the colors at the edge \
    of the picture instead of black. The segments that face the picture look the same in every \
    mode.";
pub const BARS_THRESHOLD: &str = "Pixels up to this brightness (0-255) count as black. Raise \
    it if the bars of a video are not quite black. Dark backgrounds around a window count \
    as bars too.";
pub const BARS_MIN_SIZE: &str = "Bars thinner than this, in percent of the screen size, are \
    ignored.";
pub const BARS_USE_AS_MANUAL: &str = "Switches to Manual with the bars found now, so you can \
    adjust them or keep them when the screen shows something else. The manual bars are the \
    same for all monitors, so the button is shown only while one monitor has bars.";
pub const BARS_GLOW: &str = "Fills the black bars of a captured monitor with the colors of \
    the edges of the picture, as if the picture went on. Needs Black bars to be Auto or Manual.\n\
    The glow lies over the bars, so it covers subtitles and a player's controls there: keep \
    an area free for the subtitles, or let a bar fade out under the cursor. With Manual bars the glow is shown \
    all the time, over the taskbar and the settings window if they are in a bar.\n\
    The glow is never in screenshots or recordings: it would be taken for part of the \
    picture, and the bars would not be found.";
pub const BARS_GLOW_OPACITY: &str = "How strongly the glow covers the bars. Black parts of the \
    picture stay transparent, as with the Black is transparent option.";
pub const BARS_GLOW_FADE: &str = "A bar fades out while the cursor is on it, so a player's \
    controls or subtitles in the bar can be seen. The fade time is the one of the Look \
    section.";
pub const BARS_GLOW_CUTOUT: &str = "The glow stays out of this rectangle, so the subtitles of \
    a player in the bar can be read. It is the same on every monitor, in percent of the \
    monitor, and is cut out of the bars only. The schemes above show it on every source \
    monitor, also on one whose bars have no glow.";
pub const BARS_MANUAL: &str = "Size of the bar on this side, in percent of the screen size.";
pub const MAP_AUTO: &str = "Captured monitors are highlighted; click a monitor to toggle \
    capturing it. The strips show the current glow colors.";
pub const MAP_MANUAL: &str = "The strips show the current glow colors. Choose captured \
    monitors per output below, or turn on the automatic layout.";

pub const BRIGHTNESS: &str = "Multiplies the glow color. Above 1 lets dark scenes glow brighter.";
pub const SATURATION: &str = "Color intensity: 0 is grayscale, 1 is as captured, 2 is boosted.";
pub const OPACITY: &str = "Maximum opacity of Transparent glows at the edge next to the main \
    screen. Lower values keep the windows underneath visible.\n\
    Not used with a Black backing.";
pub const BLACK_TRANSPARENT: &str = "Dark parts of a Transparent glow fade out instead of \
    dimming the windows underneath, so black bars and dark scenes leave the neighbouring \
    screen untouched.\n\
    Transparent backing only: a Black backing always fades into black.";
pub const GLOW_SPREAD: &str = "How quickly the glow fades away from the edge, as a \
    fraction of the neighbouring monitor's width (or height, for monitors above and \
    below). Smaller values give a tighter, more contained glow; larger values spread \
    further before fading.";
pub const SMOOTHING: &str = "How long color changes take. Higher values are calmer and \
    hide flicker; 0 follows the screen instantly.";

pub const ZONES: &str = "How many separate colors are taken along each edge.\n\
    1: one average color per side.\n\
    More: the glow follows the picture along the edge, like Ambilight.\n\
    The glow on the black bars takes the global value, whatever an output sets.";
pub const ZONE_DEPTH: &str = "How far into the captured screen, in pixels, colors are \
    averaged for each edge. Small values react to what is right at the border.\n\
    The glow on the black bars takes the global value, whatever an output sets.";
pub const FPS: &str = "How often the screen is sampled. Higher is more responsive and \
    uses more CPU and GPU. Changing it briefly restarts capture.";
pub const STRIDE: &str = "Only every Nth pixel of a sampled area is averaged, in both \
    directions. Higher is cheaper and usually looks the same.";

pub const OUTPUT_ENABLED: &str = "Turn this glow on or off.";
pub const MODE: &str = "What the glow of this output is drawn on. \"Use global\" follows \
    the Backing setting of the Look section.\n\
    Transparent: a layer on top of whatever that monitor shows; clicks pass through it.\n\
    Black: the monitor is used only as a light; the glow fades into black, and the window \
    takes the clicks without taking the focus (unless it fades away on hover).";
pub const BACKING: &str = "What the glow is drawn on, for all outputs that don't override it.\n\
    Transparent: a layer on top of whatever the monitor shows; clicks pass through it.\n\
    Black: the monitor is used only as a light; the glow fades into black, and the window \
    takes the clicks without taking the focus (unless it fades away on hover).";
pub const FADE_ON_HOVER: &str = "The glow of a monitor fades out completely while the \
    cursor is on that monitor, so what is underneath can be used, and comes back when the \
    cursor leaves. Works with both backings; a Black backing stops taking clicks then.\n\
    A cursor left on a side monitor keeps its glow off, and so does this settings window \
    while it is open on such a monitor.";
pub const FADE_MS: &str = "How long the fade takes, in either direction.";
pub const FADE_OUTPUT: &str = "Fade this output's glow out while the cursor is on its \
    monitor. \"Use global\" follows the Fade on hover setting of the Look section.";
pub const MAPPING: &str = "Stretch: the whole edge of the captured screen is spread over \
    the whole side of this monitor.\n\
    Aligned: only the parts of the edges that physically face each other are used \
    (for monitors of different sizes or with an offset).";
pub const OVERRIDES: &str = "Tick to use a different value for this output only. \
    Unticked, the global setting above is used.";
pub const SOURCE: &str = "The monitor whose picture is sampled.";
pub const EDGE: &str = "Which edge of the captured monitor is sampled.";
pub const TARGET: &str = "The monitor that shows the glow.";
pub const ADD: &str = "Add an output to configure by hand.";
pub const ADD_NONE: &str = "Every edge of the main monitor is linked to every other monitor \
    already.";
pub const REMOVE: &str = "Delete this output.";
pub const FORGET: &str = "Delete this output and its settings. The monitor isn't connected \
    now; if it comes back, the automatic layout creates a fresh output for it.";
pub const DETECT: &str = "Replace the outputs with what the automatic layout would \
    create, once.";

pub const PAUSE: &str = "Stop capturing and hide the glow until resumed.";
pub const AUTOSTART: &str = "Start SideGlow in the tray when you sign in to Windows. Can also \
    be switched off in Task Manager.";
pub const RESET: &str = "Restore all settings, including the outputs, to their defaults.";
pub const QUIT: &str = "Exit SideGlow. Closing this window only hides it to the tray.";
