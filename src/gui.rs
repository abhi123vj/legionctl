//! GTK window: live patterns, and the same controls as the command line.
mod studio;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use legionctl::{keyboard::Keyboard, protocol::*, signals::{Event, Signals}, system};
use std::{cell::{Cell, RefCell}, rc::Rc, time::Duration};

const STATIC: u8 = 0x0B;
const MAX_COLORS: usize = 4;
/// Effects in menu order.
const MENU: [(&str, u8); 7] = [
    ("Steady colour", STATIC),
    ("Wave", 0x05),
    ("Pulse", 0x04),
    ("Change", 0x03),
    ("Smooth", 0x06),
    ("Rainbow", 0x02),
    ("Screw", 0x01),
];
const SETUP: &str = "sudo cp 70-legionctl.rules /etc/udev/rules.d/ && \
sudo udevadm control --reload && sudo udevadm trigger --subsystem-match=hidraw";

struct Ui {
    toasts: adw::ToastOverlay,
    studio: Rc<studio::Studio>,
    problem: adw::PreferencesGroup,
    problem_text: adw::ActionRow,
    lighting: adw::PreferencesGroup,
    brightness: gtk::Scale,
    effect: adw::ComboRow,
    speed: adw::ToggleGroup,
    speed_row: adw::ActionRow,
    random: adw::SwitchRow,
    colors_row: adw::ActionRow,
    colors: Vec<gtk::ColorDialogButton>,
    color_count: Cell<usize>,
    add: gtk::Button,
    remove: gtk::Button,
    apply: gtk::Button,
    power: adw::ToggleGroup,
    fans: adw::ActionRow,
    /// True while the window is copying state in, so handlers must not write it back.
    loading: Cell<bool>,
    changing_power: Cell<bool>,
    brightness_timer: RefCell<Option<glib::SourceId>>,
}

fn toggles(items: &[(&str, &str)]) -> adw::ToggleGroup {
    let group = adw::ToggleGroup::builder().valign(gtk::Align::Center).build();
    for (name, label) in items {
        group.add(adw::Toggle::builder().name(*name).label(*label).build());
    }
    group
}

fn icon_button(icon: &str, tip: &str) -> gtk::Button {
    gtk::Button::builder().icon_name(icon).tooltip_text(tip)
        .valign(gtk::Align::Center).css_classes(["flat"]).build()
}

fn to_rgba([r, g, b]: Rgb) -> gdk::RGBA {
    let f = |c| f32::from(c) / 255.0;
    gdk::RGBA::new(f(r), f(g), f(b), 1.0)
}

fn from_rgba(c: gdk::RGBA) -> Rgb {
    [c.red(), c.green(), c.blue()].map(|v| (v * 255.0).round() as u8)
}

impl Ui {
    fn new() -> Rc<Self> {
        let dialog = gtk::ColorDialog::builder().title("Keyboard colour").with_alpha(false).build();
        let defaults = [[255, 0, 0], [0, 0, 255], [0, 255, 0], [255, 255, 0]];
        let names: Vec<_> = MENU.iter().map(|e| e.0).collect();
        let brightness = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 9.0, 1.0);
        brightness.set_width_request(240);
        brightness.set_draw_value(true);
        brightness.set_value_pos(gtk::PositionType::Right);
        let toasts = adw::ToastOverlay::new();
        Rc::new(Ui {
            studio: studio::Studio::new(&toasts),
            toasts,
            problem: adw::PreferencesGroup::builder().title("Keyboard unavailable").visible(false).build(),
            problem_text: adw::ActionRow::builder().use_markup(false).build(),
            lighting: adw::PreferencesGroup::builder().title("Keyboard lighting").build(),
            brightness,
            effect: adw::ComboRow::builder().title("Effect").model(&gtk::StringList::new(&names)).build(),
            speed: toggles(&[("1", "Slow"), ("2", "Medium"), ("3", "Fast")]),
            speed_row: adw::ActionRow::builder().title("Speed").build(),
            random: adw::SwitchRow::builder().title("Random colours").build(),
            colors_row: adw::ActionRow::builder().title("Colours").build(),
            colors: defaults.map(|c| gtk::ColorDialogButton::builder().dialog(&dialog)
                .rgba(&to_rgba(c)).valign(gtk::Align::Center).build()).into(),
            color_count: Cell::new(1),
            add: icon_button("list-add-symbolic", "Add a colour"),
            remove: icon_button("list-remove-symbolic", "Remove the last colour"),
            apply: gtk::Button::builder().label("Apply effect").halign(gtk::Align::Center)
                .margin_top(18).css_classes(["suggested-action", "pill"]).build(),
            power: toggles(&[("quiet", "Quiet"), ("balanced", "Balanced"), ("performance", "Performance")]),
            fans: adw::ActionRow::builder().title("Fans").build(),
            loading: Cell::new(false),
            changing_power: Cell::new(false),
            brightness_timer: RefCell::new(None),
        })
    }

    fn build(self: &Rc<Self>, app: &adw::Application) {
        let page = adw::PreferencesPage::new();

        let retry = gtk::Button::builder().label("Try again").valign(gtk::Align::Center).build();
        self.problem_text.add_suffix(&retry);
        self.problem.add(&self.problem_text);
        page.add(&self.problem);

        let power_row = adw::ActionRow::builder().title("Power mode").build();
        power_row.add_suffix(&self.power);
        let system = adw::PreferencesGroup::builder().title("System").build();
        system.add(&power_row);
        system.add(&self.fans);
        page.add(&system);

        let brightness_row = adw::ActionRow::builder().title("Brightness").subtitle("0 is off").build();
        brightness_row.add_suffix(&self.brightness);
        self.speed_row.add_suffix(&self.speed);
        for button in &self.colors {
            self.colors_row.add_suffix(button);
        }
        self.colors_row.add_suffix(&self.remove);
        self.colors_row.add_suffix(&self.add);
        self.lighting.add(&brightness_row);
        self.lighting.add(&self.effect);
        self.lighting.add(&self.speed_row);
        self.lighting.add(&self.random);
        self.lighting.add(&self.colors_row);
        self.lighting.add(&self.apply);
        page.add(&self.lighting);

        self.connect(&retry);
        self.load_keyboard();
        self.refresh_system();
        let weak = Rc::downgrade(self);
        glib::timeout_add_seconds_local(2, move || match weak.upgrade() {
            Some(ui) => {
                ui.refresh_system();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });

        let stack = adw::ViewStack::new();
        stack.add_titled_with_icon(&self.studio.page, Some("live"), "Live patterns", "starred-symbolic");
        stack.add_titled_with_icon(&page, Some("keyboard"), "Keyboard and power", "input-keyboard-symbolic");
        let switcher = adw::ViewSwitcher::builder().stack(&stack)
            .policy(adw::ViewSwitcherPolicy::Wide).build();
        let header = adw::HeaderBar::builder().title_widget(&switcher).build();
        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        view.set_content(Some(&stack));
        let studio = self.studio.clone();
        app.connect_shutdown(move |_| studio.shut_down());
        self.toasts.set_child(Some(&view));
        let window = adw::ApplicationWindow::builder().application(app).title("Legion Control")
            .default_width(720).default_height(700).content(&self.toasts).build();
        window.present();
        // Otherwise the setup text takes focus and starts out selected.
        if self.problem.is_visible() {
            retry.grab_focus();
        }
    }

    fn connect(self: &Rc<Self>, retry: &gtk::Button) {
        let ui = self.clone();
        retry.connect_clicked(move |_| ui.load_keyboard());
        let ui = self.clone();
        self.effect.connect_selected_notify(move |_| ui.update_rows());
        let ui = self.clone();
        self.random.connect_active_notify(move |_| ui.update_rows());
        for (button, step) in [(&self.add, 1), (&self.remove, -1)] {
            let ui = self.clone();
            button.connect_clicked(move |_| {
                let count = ui.color_count.get().saturating_add_signed(step);
                ui.color_count.set(count.clamp(1, MAX_COLORS));
                ui.update_rows();
            });
        }
        let ui = self.clone();
        self.apply.connect_clicked(move |_| {
            // A live pattern would hide the effect.
            ui.studio.stop_live();
            let result = Keyboard::open().and_then(|kb| kb.set_groups(&[ui.selected_group()]));
            ui.report(result, Some("Effect applied"));
        });
        let ui = self.clone();
        self.brightness.connect_value_changed(move |_| ui.brightness_moved());
        let ui = self.clone();
        self.power.connect_active_name_notify(move |_| ui.power_picked());
    }

    fn report(&self, result: Result<(), String>, success: Option<&str>) {
        let text = match &result {
            Ok(()) => success,
            Err(e) => Some(e.as_str()),
        };
        if let Some(text) = text {
            self.toasts.add_toast(adw::Toast::builder().title(text).use_markup(false).timeout(3).build());
        }
    }

    fn mode(&self) -> u8 {
        MENU.get(self.effect.selected() as usize).map_or(STATIC, |e| e.1)
    }

    fn selected_group(&self) -> Group {
        let mode = self.mode();
        let speed = self.speed.active_name().and_then(|s| s.parse().ok()).unwrap_or(2);
        let count = match mode {
            STATIC => 1,
            m if has_fixed_colors(m) || self.random.is_active() => 0,
            _ => self.color_count.get(),
        };
        Group::effect(mode, speed, self.colors[..count].iter().map(|b| from_rgba(b.rgba())).collect())
    }

    /// Shows only the options that the chosen effect uses.
    fn update_rows(&self) {
        let mode = self.mode();
        let steady = mode == STATIC;
        let choosable = !steady && !has_fixed_colors(mode);
        let count = if steady { 1 } else { self.color_count.get() };
        self.speed_row.set_visible(!steady);
        self.random.set_visible(choosable);
        self.colors_row.set_visible(steady || (choosable && !self.random.is_active()));
        self.colors_row.set_title(if steady { "Colour" } else { "Colours" });
        for (i, button) in self.colors.iter().enumerate() {
            button.set_visible(i < count);
        }
        self.add.set_visible(choosable);
        self.remove.set_visible(choosable);
        self.add.set_sensitive(count < MAX_COLORS);
        self.remove.set_sensitive(count > 1);
    }

    fn load_keyboard(&self) {
        let state = Keyboard::open().and_then(|kb| Ok((kb.brightness()?, kb.groups()?)));
        self.problem.set_visible(state.is_err());
        self.lighting.set_sensitive(state.is_ok());
        self.loading.set(true);
        match state {
            Ok((level, groups)) => {
                self.brightness.set_value(level.into());
                self.lighting.set_description((groups.len() > 1)
                    .then_some("This profile has several effects. Applying one replaces them all."));
                if let Some(group) = groups.first() {
                    self.show_group(group);
                }
            }
            Err(e) => {
                let denied = e.contains("no permission");
                self.problem_text.set_title(&e);
                self.problem_text.set_subtitle(&if denied {
                    format!("From the project folder, run:\n{SETUP}\n\nThis lets every program you run \
                             access the lighting device, which can also carry some key events.")
                } else {
                    String::new()
                });
                self.problem_text.set_subtitle_selectable(denied);
            }
        }
        self.loading.set(false);
        self.update_rows();
    }

    fn show_group(&self, group: &Group) {
        if let Some(i) = MENU.iter().position(|e| e.1 == group.mode) {
            self.effect.set_selected(i as u32);
        }
        self.speed.set_active_name(Some(&group.speed.clamp(1, 3).to_string()));
        self.random.set_active(group.colors.is_empty());
        self.color_count.set(group.colors.len().clamp(1, MAX_COLORS));
        for (button, color) in self.colors.iter().zip(&group.colors) {
            button.set_rgba(&to_rgba(*color));
        }
    }

    /// Waits for the slider to settle so a drag is one write, not dozens.
    fn brightness_moved(self: &Rc<Self>) {
        if self.loading.get() {
            return;
        }
        if let Some(timer) = self.brightness_timer.take() {
            timer.remove();
        }
        let ui = self.clone();
        let timer = glib::timeout_add_local_once(Duration::from_millis(250), move || {
            ui.brightness_timer.take();
            let level = ui.brightness.value().round() as u8;
            ui.report(Keyboard::open().and_then(|kb| kb.set_brightness(level)), None);
        });
        self.brightness_timer.replace(Some(timer));
    }

    fn power_picked(self: &Rc<Self>) {
        let Some(mode) = self.power.active_name().filter(|_| !self.loading.get()) else { return };
        self.changing_power.set(true);
        self.power.set_sensitive(false);
        let ui = self.clone();
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || system::set_power(&mode)).await
                .unwrap_or_else(|_| Err("could not change the power mode".into()));
            ui.report(result, None);
            ui.changing_power.set(false);
            ui.power.set_sensitive(true);
            ui.refresh_system();
        });
    }

    /// Follows changes made elsewhere, such as Fn+Q or GNOME's quick settings.
    fn refresh_system(&self) {
        let fans: Vec<_> = system::fans().iter().map(|(n, rpm)| format!("Fan {n}: {rpm} RPM")).collect();
        self.fans.set_subtitle(&if fans.is_empty() { "Unavailable".into() } else { fans.join("   ") });
        if self.changing_power.get() {
            return;
        }
        let mode = system::power_mode();
        let name = match mode.as_deref() {
            Some("low-power" | "quiet") => Some("quiet"),
            Some("balanced") => Some("balanced"),
            Some("performance") => Some("performance"),
            _ => None,
        };
        self.loading.set(true);
        self.power.set_active_name(name);
        self.loading.set(false);
    }
}

fn main() -> glib::ExitCode {
    // Before any other thread exists, so that they all leave these signals to this one.
    let signals = Signals::catch();
    let app = adw::Application::builder().application_id("local.legionctl.Gui").build();
    if let Ok(signals) = signals {
        // Ending through the normal path hands the lighting back first.
        std::thread::spawn(move || {
            if matches!(signals.wait(None, None), Ok(Event::Signal)) {
                glib::MainContext::default().invoke(move || {
                    if let Some(app) = gio::Application::default() {
                        app.quit();
                    }
                });
            }
        });
    }
    app.connect_activate(|app| match app.active_window() {
        Some(window) => window.present(),
        None => Ui::new().build(app),
    });
    app.run()
}
