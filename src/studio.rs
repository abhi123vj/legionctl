//! The "Live patterns" page: a picture of the keyboard and the patterns to play on it.
use adw::prelude::*;
use gtk::{cairo, glib};
use legionctl::lighting::effects::{sample, Pattern};
use legionctl::lighting::engine::{Engine, Settings, LAMPS};
use legionctl::lighting::layout::{strip_at, strip_edges, WIDTH_MM};
use legionctl::protocol::Rgb;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

/// Space around the keys, in the same millimetres as the strips.
const MARGIN: f64 = 7.0;
const HEIGHT_MM: f64 = 119.0;
const ROWS: f64 = 5.7;

/// One row of keys: label, width, and height in rows. An empty label leaves a gap.
type Row = &'static [(&'static str, f64, f64)];

/// Drawn from the usual US layout; only the strip positions come from the keyboard.
const KEYS: [Row; 6] = [
    &[
        ("Esc", 0.95, 0.7), ("F1", 0.95, 0.7), ("F2", 0.95, 0.7), ("F3", 0.95, 0.7),
        ("F4", 0.95, 0.7), ("F5", 0.95, 0.7), ("F6", 0.95, 0.7), ("F7", 0.95, 0.7),
        ("F8", 0.95, 0.7), ("F9", 0.95, 0.7), ("F10", 0.95, 0.7), ("F11", 0.95, 0.7),
        ("F12", 0.95, 0.7), ("Ins", 0.95, 0.7), ("Prt", 0.95, 0.7), ("Del", 0.95, 0.7),
        ("Hm", 0.95, 0.7), ("End", 0.95, 0.7), ("PgU", 0.95, 0.7), ("PgD", 0.95, 0.7),
    ],
    &[
        ("`", 1.0, 1.0), ("1", 1.0, 1.0), ("2", 1.0, 1.0), ("3", 1.0, 1.0), ("4", 1.0, 1.0),
        ("5", 1.0, 1.0), ("6", 1.0, 1.0), ("7", 1.0, 1.0), ("8", 1.0, 1.0), ("9", 1.0, 1.0),
        ("0", 1.0, 1.0), ("-", 1.0, 1.0), ("=", 1.0, 1.0), ("Bksp", 2.0, 1.0),
        ("Num", 1.0, 1.0), ("/", 1.0, 1.0), ("*", 1.0, 1.0), ("-", 1.0, 1.0),
    ],
    &[
        ("Tab", 1.5, 1.0), ("Q", 1.0, 1.0), ("W", 1.0, 1.0), ("E", 1.0, 1.0), ("R", 1.0, 1.0),
        ("T", 1.0, 1.0), ("Y", 1.0, 1.0), ("U", 1.0, 1.0), ("I", 1.0, 1.0), ("O", 1.0, 1.0),
        ("P", 1.0, 1.0), ("[", 1.0, 1.0), ("]", 1.0, 1.0), ("\\", 1.5, 1.0),
        ("7", 1.0, 1.0), ("8", 1.0, 1.0), ("9", 1.0, 1.0), ("+", 1.0, 2.0),
    ],
    &[
        ("Caps", 1.75, 1.0), ("A", 1.0, 1.0), ("S", 1.0, 1.0), ("D", 1.0, 1.0), ("F", 1.0, 1.0),
        ("G", 1.0, 1.0), ("H", 1.0, 1.0), ("J", 1.0, 1.0), ("K", 1.0, 1.0), ("L", 1.0, 1.0),
        (";", 1.0, 1.0), ("'", 1.0, 1.0), ("Enter", 2.25, 1.0),
        ("4", 1.0, 1.0), ("5", 1.0, 1.0), ("6", 1.0, 1.0), ("", 1.0, 1.0),
    ],
    &[
        ("Shift", 2.25, 1.0), ("Z", 1.0, 1.0), ("X", 1.0, 1.0), ("C", 1.0, 1.0), ("V", 1.0, 1.0),
        ("B", 1.0, 1.0), ("N", 1.0, 1.0), ("M", 1.0, 1.0), (",", 1.0, 1.0), (".", 1.0, 1.0),
        ("/", 1.0, 1.0), ("Shift", 2.75, 1.0),
        ("1", 1.0, 1.0), ("2", 1.0, 1.0), ("3", 1.0, 1.0), ("Ent", 1.0, 2.0),
    ],
    &[
        ("Ctrl", 1.25, 1.0), ("Fn", 1.0, 1.0), ("Win", 1.0, 1.0), ("Alt", 1.0, 1.0),
        ("", 5.75, 1.0), ("Alt", 1.0, 1.0), ("Ctrl", 1.0, 1.0), ("<", 1.0, 1.0),
        ("^v", 1.0, 1.0), (">", 1.0, 1.0),
        ("0", 2.0, 1.0), (".", 1.0, 1.0), ("", 1.0, 1.0),
    ],
];

pub struct Studio {
    pub page: gtk::Widget,
    toasts: adw::ToastOverlay,
    engine: RefCell<Engine>,
    area: gtk::DrawingArea,
    live: adw::SwitchRow,
    buttons: Vec<(Pattern, gtk::ToggleButton)>,
    speed_row: adw::ActionRow,
    speed: gtk::Scale,
    colors_row: adw::ActionRow,
    colors: Vec<gtk::ColorDialogButton>,
    brush_row: adw::ActionRow,
    brush: gtk::ColorDialogButton,
    fill: gtk::Button,
    paint: Cell<[Rgb; LAMPS]>,
    frame: Cell<[Rgb; LAMPS]>,
    ticking: Cell<bool>,
    keys: RefCell<Option<Keys>>,
}

/// The keys drawn once for one size, with see-through gaps and letters for the light.
struct Keys {
    size: (i32, i32, i32),
    image: cairo::ImageSurface,
}

fn color_button(dialog: &gtk::ColorDialog, color: Rgb) -> gtk::ColorDialogButton {
    gtk::ColorDialogButton::builder()
        .dialog(dialog)
        .rgba(&crate::to_rgba(color))
        .valign(gtk::Align::Center)
        .build()
}

impl Studio {
    pub fn new(toasts: &adw::ToastOverlay) -> Rc<Self> {
        let palette = [[0, 255, 140], [0, 90, 255], [170, 0, 255]];
        let paint = std::array::from_fn(|i| sample(&palette, i as f64 / LAMPS as f64));
        let dialog = gtk::ColorDialog::builder()
            .title("Pattern colour")
            .with_alpha(false)
            .build();

        let area = gtk::DrawingArea::builder()
            .content_width(560)
            .content_height(214)
            .hexpand(true)
            .build();
        area.set_accessible_role(gtk::AccessibleRole::Img);
        area.update_property(&[gtk::accessible::Property::Label(
            "Keyboard with 24 lighting strips",
        )]);

        let speed = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.25, 3.0, 0.05);
        speed.set_value(1.0);
        speed.set_width_request(240);
        speed.add_mark(1.0, gtk::PositionType::Bottom, None);

        let mut buttons: Vec<(Pattern, gtk::ToggleButton)> = Vec::new();
        for pattern in Pattern::ALL {
            let button = gtk::ToggleButton::with_label(pattern.name());
            match buttons.first() {
                Some((_, first)) => button.set_group(Some(first)),
                None => button.set_active(true),
            }
            buttons.push((pattern, button));
        }

        let page = adw::PreferencesPage::new();
        let studio = Rc::new(Studio {
            page: page.clone().upcast(),
            toasts: toasts.clone(),
            engine: RefCell::new(Engine::start()),
            area,
            live: adw::SwitchRow::builder()
                .title("Show on keyboard")
                .subtitle("Its own lighting returns when this is off or the window closes")
                .build(),
            buttons,
            speed_row: adw::ActionRow::builder().title("Speed").build(),
            speed,
            colors_row: adw::ActionRow::builder().title("Colours").build(),
            colors: palette.map(|c| color_button(&dialog, c)).into(),
            brush_row: adw::ActionRow::builder()
                .title("Brush")
                .subtitle("Click or drag across the keyboard to paint")
                .build(),
            brush: color_button(&dialog, [255, 80, 0]),
            fill: gtk::Button::builder()
                .label("Fill all")
                .valign(gtk::Align::Center)
                .build(),
            paint: Cell::new(paint),
            frame: Cell::new([[0; 3]; LAMPS]),
            ticking: Cell::new(false),
            keys: RefCell::new(None),
        });
        studio.build(&page);
        studio.connect();
        studio.changed();
        studio
    }

    fn build(&self, page: &adw::PreferencesPage) {
        let board = adw::PreferencesGroup::new();
        board.add(&self.area);
        page.add(&board);

        let live = adw::PreferencesGroup::new();
        live.add(&self.live);
        page.add(&live);

        let choices = adw::WrapBox::builder()
            .child_spacing(6)
            .line_spacing(6)
            .build();
        for (_, button) in &self.buttons {
            choices.append(button);
        }
        let patterns = adw::PreferencesGroup::builder().title("Pattern").build();
        patterns.add(&choices);
        page.add(&patterns);

        self.speed_row.add_suffix(&self.speed);
        for button in &self.colors {
            self.colors_row.add_suffix(button);
        }
        self.brush_row.add_suffix(&self.fill);
        self.brush_row.add_suffix(&self.brush);
        let options = adw::PreferencesGroup::new();
        options.add(&self.speed_row);
        options.add(&self.colors_row);
        options.add(&self.brush_row);
        page.add(&options);
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.area.set_draw_func(move |area, cr, width, height| {
            if let Some(studio) = weak.upgrade() {
                let size = (width, height, area.scale_factor());
                // A failed drawing call only spoils this one frame.
                let _ = draw(cr, size, &studio.frame.get(), &mut studio.keys.borrow_mut());
            }
        });
        let changed = |studio: &Rc<Self>| {
            let weak = Rc::downgrade(studio);
            move || {
                if let Some(studio) = weak.upgrade() {
                    studio.changed();
                }
            }
        };
        let f = changed(self);
        self.live.connect_active_notify(move |_| f());
        let f = changed(self);
        self.speed.connect_value_changed(move |_| f());
        let f = changed(self);
        self.area.connect_map(move |_| f());
        let f = changed(self);
        self.area.connect_unmap(move |_| f());
        for (_, button) in &self.buttons {
            let f = changed(self);
            button.connect_toggled(move |b| {
                if b.is_active() {
                    f();
                }
            });
        }
        for button in &self.colors {
            let f = changed(self);
            button.connect_rgba_notify(move |_| f());
        }

        let weak = Rc::downgrade(self);
        self.fill.connect_clicked(move |_| {
            if let Some(studio) = weak.upgrade() {
                studio.paint.set([crate::from_rgba(studio.brush.rgba()); LAMPS]);
                studio.changed();
            }
        });
        let drag = gtk::GestureDrag::new();
        let weak = Rc::downgrade(self);
        drag.connect_drag_begin(move |_, x, _| {
            if let Some(studio) = weak.upgrade() {
                studio.paint_at(x);
            }
        });
        let weak = Rc::downgrade(self);
        drag.connect_drag_update(move |drag, dx, _| {
            if let (Some(studio), Some((x, _))) = (weak.upgrade(), drag.start_point()) {
                studio.paint_at(x + dx);
            }
        });
        self.area.add_controller(drag);
    }

    fn pattern(&self) -> Pattern {
        let active = self.buttons.iter().find(|(_, b)| b.is_active());
        active.map_or(Pattern::Paint, |(p, _)| *p)
    }

    fn paint_at(self: &Rc<Self>, x: f64) {
        let (left, scale) = placement(self.area.width().into(), self.area.height().into());
        let strip = strip_at((x - left) / scale - MARGIN);
        let color = crate::from_rgba(self.brush.rgba());
        let mut paint = self.paint.get();
        if self.pattern() == Pattern::Paint && paint[strip] == color {
            return;
        }
        paint[strip] = color;
        self.paint.set(paint);
        if self.pattern() == Pattern::Paint {
            self.changed();
        } else if let Some((_, button)) = self.buttons.iter().find(|(p, _)| *p == Pattern::Paint) {
            button.set_active(true); // which calls `changed`
        }
    }

    /// Sends the current choices to the engine and shows only the options in use.
    fn changed(self: &Rc<Self>) {
        let pattern = self.pattern();
        self.speed_row.set_visible(pattern.animated());
        self.colors_row.set_visible(pattern.uses_colors());
        self.brush_row.set_visible(pattern == Pattern::Paint);
        self.engine.borrow().set(Settings {
            pattern,
            speed: self.speed.value(),
            colors: self.colors.iter().map(|b| crate::from_rgba(b.rgba())).collect(),
            paint: self.paint.get(),
            preview: self.area.is_mapped(),
            live: self.live.is_active(),
        });
        self.tick();
    }

    /// Follows the engine while there is something to show, and sleeps otherwise.
    fn tick(self: &Rc<Self>) {
        if self.ticking.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(33), move || {
            let Some(studio) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let now = studio.engine.borrow().snapshot();
            if studio.frame.replace(now.frame) != now.frame {
                studio.area.queue_draw();
            }
            if let Some(error) = now.error {
                studio.live.set_active(false);
                let toast = adw::Toast::builder().title(error).use_markup(false).build();
                studio.toasts.add_toast(toast);
            }
            if studio.area.is_mapped() || studio.live.is_active() {
                return glib::ControlFlow::Continue;
            }
            studio.ticking.set(false);
            glib::ControlFlow::Break
        });
    }

    /// Turns the live pattern off, for when the keyboard's own effect should show.
    pub fn stop_live(&self) {
        self.live.set_active(false);
    }

    /// Hands the lighting back. Call before the program ends.
    pub fn shut_down(&self) {
        self.engine.borrow_mut().stop();
    }
}

/// Left offset and pixels per millimetre of the picture, which is centred.
fn placement(width: f64, height: f64) -> (f64, f64) {
    let (w, h) = (WIDTH_MM + 2.0 * MARGIN, HEIGHT_MM + 2.0 * MARGIN);
    let scale = (width / w).min(height / h);
    ((width - w * scale) / 2.0, scale)
}

fn rounded(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    use std::f64::consts::FRAC_PI_2;
    cr.new_sub_path();
    for (cx, cy, turn) in [
        (x + w - r, y + r, -1.0),
        (x + w - r, y + h - r, 0.0),
        (x + r, y + h - r, 1.0),
        (x + r, y + r, 2.0),
    ] {
        cr.arc(cx, cy, r, turn * FRAC_PI_2, (turn + 1.0) * FRAC_PI_2);
    }
    cr.close_path();
}

fn draw(
    cr: &cairo::Context,
    size: (i32, i32, i32),
    frame: &[Rgb; LAMPS],
    keys: &mut Option<Keys>,
) -> Result<(), cairo::Error> {
    let (width, height) = (f64::from(size.0), f64::from(size.1));
    let keys = match keys {
        Some(k) if k.size == size => k,
        _ => keys.insert(Keys {
            size,
            image: draw_keys(size)?,
        }),
    };
    let (left, scale) = placement(width, height);
    let top = (height - (HEIGHT_MM + 2.0 * MARGIN) * scale) / 2.0;

    // Blending between neighbouring strips matches how the light spreads.
    let start = left + MARGIN * scale;
    let light = cairo::LinearGradient::new(start, 0.0, start + WIDTH_MM * scale, 0.0);
    for (i, color) in frame.iter().enumerate() {
        let (from, to) = strip_edges(i);
        let [r, g, b] = color.map(|c| f64::from(c) / 255.0);
        light.add_color_stop_rgb((from + to) / 2.0 / WIDTH_MM, r, g, b);
    }
    // Slightly inside the case, so that no light shows at its rounded corners.
    let inset = 4.0 * scale;
    cr.rectangle(
        left + inset,
        top + inset,
        (WIDTH_MM + 2.0 * MARGIN) * scale - 2.0 * inset,
        (HEIGHT_MM + 2.0 * MARGIN) * scale - 2.0 * inset,
    );
    cr.set_source(&light)?;
    cr.fill()?;
    cr.set_source_surface(&keys.image, 0.0, 0.0)?;
    cr.paint()
}

fn draw_keys(size: (i32, i32, i32)) -> Result<cairo::ImageSurface, cairo::Error> {
    let (width, height, factor) = size;
    let image =
        cairo::ImageSurface::create(cairo::Format::ARgb32, width * factor, height * factor)?;
    image.set_device_scale(factor.into(), factor.into());
    let cr = cairo::Context::new(&image)?;
    let (left, scale) = placement(width.into(), height.into());
    let top = (f64::from(height) - (HEIGHT_MM + 2.0 * MARGIN) * scale) / 2.0;
    cr.translate(left, top);
    cr.scale(scale, scale);
    rounded(
        &cr,
        0.0,
        0.0,
        WIDTH_MM + 2.0 * MARGIN,
        HEIGHT_MM + 2.0 * MARGIN,
        6.0,
    );
    cr.set_source_rgb(0.075, 0.078, 0.086);
    cr.fill()?;
    cr.translate(MARGIN, MARGIN);
    // From here each shape replaces what is under it, including how see-through it is.
    cr.set_operator(cairo::Operator::Source);
    rounded(&cr, -1.5, -1.5, WIDTH_MM + 3.0, HEIGHT_MM + 3.0, 3.0);
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.4);
    cr.fill()?;

    cr.select_font_face(
        "sans-serif",
        cairo::FontSlant::Normal,
        cairo::FontWeight::Bold,
    );
    let unit = HEIGHT_MM / ROWS;
    let mut y = 0.0;
    for row in KEYS {
        let total: f64 = row.iter().map(|k| k.1).sum();
        let mut x = 0.0;
        for (label, key_width, rows) in row {
            let w = key_width / total * WIDTH_MM;
            if *label == "^v" {
                key(&cr, "^", x, y, w, unit / 2.0)?;
                key(&cr, "v", x, y + unit / 2.0, w, unit / 2.0)?;
            } else if !label.is_empty() || *key_width > 5.0 {
                // The space bar is the one wide key without a label.
                key(&cr, label, x, y, w, rows * unit)?;
            }
            x += w;
        }
        y += row[0].2 * unit;
    }
    Ok(image)
}

fn key(
    cr: &cairo::Context,
    label: &str,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
) -> Result<(), cairo::Error> {
    const GAP: f64 = 0.9;
    rounded(cr, x + GAP, y + GAP, w - 2.0 * GAP, h - 2.0 * GAP, 1.6);
    cr.set_source_rgb(0.12, 0.125, 0.137);
    cr.fill()?;
    let font = if label.len() > 1 { 4.2 } else { 6.0 };
    cr.set_font_size(font);
    let size = cr.text_extents(label)?;
    // One baseline for every key; capitals are about 0.72 of the font size tall.
    cr.move_to(
        x + (w - size.width()) / 2.0 - size.x_bearing(),
        y + (h + font * 0.72) / 2.0,
    );
    cr.text_path(label);
    // Lets most of the light through, and stays readable while the lights are dark.
    cr.set_source_rgba(0.9, 0.92, 0.95, 0.35);
    cr.fill()
}
