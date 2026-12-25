use crate::config::{AvatarConfig, Config, TrailConfig, WindowConfig};
use crate::AvatarProblem;
use anyhow::Result;
use eframe::egui;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::time::Duration;

pub fn run_settings_window(
    config_path: PathBuf,
    initial_config: Config,
    apply_tx: Sender<Config>,
    avatar_problem: AvatarProblem,
) -> Result<()> {
    let window_icon = crate::icon::load_window_icon().ok();
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([540.0, 720.0])
        .with_min_inner_size([420.0, 320.0])
        .with_resizable(true)
        .with_title("Cursor Trail Settings");
    if let Some(icon) = window_icon {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        event_loop_builder: Some(Box::new(|builder| {
            #[cfg(target_os = "windows")]
            {
                use winit::platform::windows::EventLoopBuilderExtWindows;
                builder.with_any_thread(true);
            }
        })),
        ..Default::default()
    };

    eframe::run_native(
        "Cursor Trail Settings",
        options,
        Box::new(move |_ctx| {
            Ok(Box::new(SettingsApp {
                config_path,
                config: initial_config.clone(),
                draft: initial_config,
                apply_tx: apply_tx.clone(),
                status: String::new(),
                rejected_avatar: None,
                avatar_problem,
            }))
        }),
    )
    .map_err(|error| anyhow::anyhow!("{error}"))
}

struct SettingsApp {
    config_path: PathBuf,
    config: Config,
    draft: Config,
    apply_tx: Sender<Config>,
    status: String,
    /// Why the avatar path in the last save was not saved.
    rejected_avatar: Option<String>,
    /// Why the running app could not load its avatar image.
    avatar_problem: AvatarProblem,
}

impl eframe::App for SettingsApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // The app reports avatar problems from its own thread.
        ctx.request_repaint_after(Duration::from_millis(500));

        egui::TopBottomPanel::bottom("settings_actions").show(ctx, |ui| {
            ui.add_space(4.0);
            if !self.status.is_empty() {
                ui.label(&self.status);
            }
            ui.horizontal_wrapped(|ui| {
                if ui.button("Save && Apply").clicked() {
                    self.save_and_apply();
                }
                if ui.button("Revert").clicked() {
                    self.draft = self.config.clone();
                    self.rejected_avatar = None;
                    self.status = "Reverted unsaved changes.".to_string();
                }
                if ui.button("Close").clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
            ui.add_space(4.0);
        });

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("Cursor Trail Settings");
            ui.add_space(8.0);

            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());

                    section_header(ui, "Trail", || {
                        self.draft.trail.reset_defaults_preserving_state();
                        self.status = "Trail reset to defaults.".to_string();
                    });
                    ui.group(|ui| {
                        ui.set_min_width(ui.available_width() - 8.0);
                        trail_settings(ui, &mut self.draft.trail);
                    });

                    ui.add_space(12.0);

                    section_header(ui, "Hanging Avatar", || {
                        self.draft.avatar.reset_defaults_preserving_state();
                        self.status = "Avatar reset to defaults.".to_string();
                    });
                    ui.group(|ui| {
                        ui.set_min_width(ui.available_width() - 8.0);
                        let problem = self.rejected_avatar.clone().or_else(|| {
                            let problem = self.avatar_problem.lock();
                            problem.unwrap_or_else(|error| error.into_inner()).clone()
                        });
                        avatar_settings(ui, &mut self.draft.avatar, problem.as_deref());
                    });

                    ui.add_space(12.0);

                    section_header(ui, "Window", || {
                        self.draft.window.reset_defaults();
                        self.status = "Window reset to defaults.".to_string();
                    });
                    ui.group(|ui| {
                        ui.set_min_width(ui.available_width() - 8.0);
                        window_settings(ui, &mut self.draft.window);
                    });

                    ui.add_space(8.0);
                });
        });
    }
}

impl SettingsApp {
    fn save_and_apply(&mut self) {
        // A wrong avatar path is not saved, so the next start still finds the last image that worked.
        let mut config = self.draft.clone();
        self.rejected_avatar = None;
        if config.avatar.image_path != self.config.avatar.image_path {
            if let Some(path) = &config.avatar.image_path {
                if let Err(error) = crate::open_avatar_image(path) {
                    self.rejected_avatar = Some(format!("{error:#}"));
                    config.avatar.image_path = self.config.avatar.image_path.clone();
                }
            }
        }

        match config.save(&self.config_path) {
            Ok(()) => {
                self.config = config;
                let _ = self.apply_tx.send(self.config.clone());
                self.status = match self.rejected_avatar {
                    None => "Saved and applied.".to_string(),
                    Some(_) => "Saved and applied, except for the avatar image.".to_string(),
                };
            }
            Err(error) => {
                self.status = format!("Save failed: {error}");
            }
        }
    }
}

fn section_header(ui: &mut egui::Ui, title: &str, on_reset: impl FnOnce()) {
    ui.horizontal(|ui| {
        ui.strong(title);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Reset defaults").clicked() {
                on_reset();
            }
        });
    });
    ui.add_space(4.0);
}

fn trail_settings(ui: &mut egui::Ui, trail: &mut TrailConfig) {
    ui.checkbox(&mut trail.enabled, "Enabled");
    color_picker_rgba(ui, "Color", &mut trail.color);
    ui.add(
        egui::Slider::new(&mut trail.max_length, 20.0..=500.0).text("Max length (px)"),
    );
    ui.add(
        egui::Slider::new(&mut trail.width, 1.0..=20.0).text("Width (px)"),
    );
    ui.add(
        egui::Slider::new(&mut trail.taper, 0.0..=1.0).text("Taper"),
    );
    ui.label(
        "Taper pinches to a sharp point at the tail. Higher values keep full width closer to the cursor only.",
    );
    ui.add(
        egui::Slider::new(&mut trail.kill_time, 0.0..=1.0).text("Kill time (s)"),
    );
    ui.label("Kill time retracts the trail toward the cursor when stopped. 0 = off.");
}

fn avatar_settings(ui: &mut egui::Ui, avatar: &mut AvatarConfig, problem: Option<&str>) {
    ui.checkbox(&mut avatar.enabled, "Enabled");

    let mut path_text = avatar
        .image_path
        .as_ref()
        .map(|path| path.display().to_string())
        .unwrap_or_default();

    ui.horizontal(|ui| {
        ui.label("Image path");
        if ui
            .add(
                egui::TextEdit::singleline(&mut path_text)
                    .desired_width(ui.available_width() - 80.0),
            )
            .changed()
        {
            avatar.image_path = if path_text.trim().is_empty() {
                None
            } else {
                Some(PathBuf::from(path_text.trim()))
            };
        }
    });
    if let Some(problem) = problem {
        ui.colored_label(ui.visuals().error_fg_color, problem);
        ui.label("The last avatar that worked, or the default circle, is shown instead.");
    }

    ui.add(
        egui::Slider::new(&mut avatar.string_length, 20.0..=300.0).text("String length"),
    );
    ui.add(
        egui::Slider::new(&mut avatar.string_slack, 0.05..=1.0).text("String slack"),
    );
    ui.label("How much the string can compress and stretch while coiling.");
    ui.add(
        egui::Slider::new(&mut avatar.size, 16.0..=160.0).text("Avatar size"),
    );
    ui.add(
        egui::Slider::new(&mut avatar.gravity, 0.0..=12000.0).text("Gravity"),
    );
    ui.label("Pulls the avatar downward. 0 = floating.");
    ui.add(
        egui::Slider::new(&mut avatar.damping, 0.0..=1.0).text("Swing decay"),
    );
    ui.label("How quickly swinging settles. 0 = endless swing, 1 = instant stop.");
    color_picker_rgba(ui, "String color", &mut avatar.string_color);
    ui.add(
        egui::Slider::new(&mut avatar.string_width, 1.0..=8.0).text("String width"),
    );
}

fn window_settings(ui: &mut egui::Ui, window: &mut WindowConfig) {
    ui.add(egui::Slider::new(&mut window.fps, 15..=360).text("FPS"));
    ui.label("Overlay redraw rate. Higher is smoother but uses more CPU.");
    ui.add(
        egui::Slider::new(&mut window.hide_after_idle_secs, 0.0..=10.0).text("Hide after idle (s)"),
    );
    ui.label(
        "Hides trail and avatar when the cursor stops moving. Matches YouTube-style auto-hide. 0 = off.",
    );
}

fn color_picker_rgba(ui: &mut egui::Ui, label: &str, color: &mut [u8; 4]) {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.color_edit_button_srgba_unmultiplied(color);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wrong_avatar_path_is_not_saved() {
        let dir = std::env::temp_dir().join(format!("cursor-trail-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let good = dir.join("good.png");
        image::RgbaImage::new(4, 4).save(&good).unwrap();

        let mut config = Config::default();
        config.avatar.enabled = true;
        config.avatar.image_path = Some(good.clone());
        let (apply_tx, apply_rx) = std::sync::mpsc::channel();
        let mut app = SettingsApp {
            config_path: dir.join("config.toml"),
            config: config.clone(),
            draft: config,
            apply_tx,
            status: String::new(),
            rejected_avatar: None,
            avatar_problem: AvatarProblem::default(),
        };
        app.draft.avatar.image_path = Some(dir.join("missing.png"));
        app.draft.trail.width = 9.0;
        app.save_and_apply();

        let saved = Config::load(&app.config_path).unwrap();
        assert_eq!(saved.avatar.image_path, Some(good.clone()));
        assert_eq!(saved.trail.width, 9.0);
        assert_eq!(apply_rx.recv().unwrap().avatar.image_path, Some(good));
        assert!(app.rejected_avatar.as_ref().unwrap().contains("missing.png"));

        app.draft.avatar.image_path = None;
        app.save_and_apply();
        let saved = Config::load(&app.config_path).unwrap();
        assert_eq!(saved.avatar.image_path, None);
        assert_eq!(app.rejected_avatar, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_avatar_problem_is_shown() {
        let shown = |problem| {
            let output = egui::Context::default().run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    avatar_settings(ui, &mut AvatarConfig::default(), problem);
                });
            });
            format!("{:?}", output.shapes).contains("no such picture")
        };

        assert!(shown(Some("no such picture")));
        assert!(!shown(None));
    }
}
