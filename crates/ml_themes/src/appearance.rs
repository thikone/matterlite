// SPDX-License-Identifier: AGPL-3.0-only
// Derived from warp-terminal `app/src/appearance.rs` @ 5bb7bcc6a — adapted for MatterLite.
// Original: Copyright (C) 2020-2026 Denver Technologies, Inc.

//! Keeps the app-wide [`Appearance`] in sync with the theme settings and the OS light/dark mode.

use anyhow::{Context as _, Result, anyhow};
use settings::Setting as _;
pub use warp_core::ui::appearance::{Appearance, AppearanceEvent};
use warp_core::ui::theme::WarpTheme;
use warpui::elements::DEFAULT_UI_LINE_HEIGHT_RATIO;
use warpui::fonts::{FamilyId, Weight};
use warpui::{AppContext, AssetProvider, Entity, ModelContext, SingletonEntity};

use crate::custom_themes::load_theme_configs;
use crate::settings::{ThemeSettings, active_theme_kind};
use crate::theme::{ThemeKind, WarpThemeConfig};

/// Monospace font size used for code blocks and the code editor.
pub const DEFAULT_MONOSPACE_FONT_SIZE: f32 = 13.0;

/// Owns the theme registry and pushes theme changes into [`Appearance`]: when the theme
/// settings change, when the OS switches between light and dark mode, and while a theme is
/// previewed (transient theme) in the theme chooser.
///
/// The registry holds the built-in themes and the custom themes from the themes directory,
/// read at startup and again by [`Self::reload_themes`].
pub struct AppearanceManager {
    themes: WarpThemeConfig,
    /// The theme previewed in the chooser, resolved at each refresh so a change to it (the
    /// account's theme arriving, say) shows at once.
    transient_theme: Option<ThemeKind>,
    /// The signed-in account's theme, shown for [`ThemeKind::MattermostAccount`].
    account_theme: Option<WarpTheme>,
    /// A theme not saved yet, shown over everything else while it is made (the theme
    /// creator and the colour editor, M9 step 6).
    preview: Option<WarpTheme>,
}

impl AppearanceManager {
    pub fn new(themes: WarpThemeConfig, ctx: &mut ModelContext<Self>) -> Self {
        ctx.subscribe_to_model(&ThemeSettings::handle(ctx), move |me, _, _event, ctx| {
            me.refresh_theme_state(ctx);
        });
        Self {
            themes,
            transient_theme: None,
            account_theme: None,
            preview: None,
        }
    }

    /// Sets the signed-in account's theme (`None`: signed out or no theme preference, which
    /// shows Mattermost Denim). It applies when the theme setting is "Mattermost account".
    pub fn set_account_theme(&mut self, theme: Option<WarpTheme>, ctx: &mut ModelContext<Self>) {
        if self.account_theme == theme {
            return;
        }
        self.account_theme = theme;
        self.insert_account_theme();
        ctx.emit(AppearanceManagerEvent::ThemesChanged);
        self.refresh_theme_state(ctx);
    }

    pub fn account_theme(&self) -> Option<&WarpTheme> {
        self.account_theme.as_ref()
    }

    fn insert_account_theme(&mut self) {
        let theme = self
            .account_theme
            .clone()
            .unwrap_or_else(|| crate::mattermost::builtin(crate::mattermost::DEFAULT_KEY));
        self.themes
            .add_new_theme(ThemeKind::MattermostAccount, theme);
    }

    /// Re-reads the custom themes from the themes directory, then re-applies the active theme
    /// (an edited custom theme takes effect at once).
    pub fn reload_themes(&mut self, ctx: &mut ModelContext<Self>) {
        self.themes = load_theme_configs(&warp_core::paths::themes_dir());
        self.insert_account_theme();
        ctx.emit(AppearanceManagerEvent::ThemesChanged);
        self.refresh_theme_state(ctx);
    }

    /// Deletes a custom theme's file, and its background image when that lies in the themes
    /// directory (Warp's theme deletion). A theme setting that named it goes back to its
    /// default; then the themes are read again.
    pub fn delete_custom_theme(
        &mut self,
        kind: &ThemeKind,
        ctx: &mut ModelContext<Self>,
    ) -> Result<()> {
        let (ThemeKind::Custom(custom) | ThemeKind::CustomBase16(custom)) = kind else {
            return Err(anyhow!("{kind} is a built-in theme"));
        };
        crate::theme_files::delete_theme_files(&custom.path(), &warp_core::paths::themes_dir())?;
        let settings = ThemeSettings::handle(ctx);
        let (theme, system) = {
            let settings = settings.as_ref(ctx);
            (
                settings.theme_kind.value().clone(),
                settings.selected_system_themes.value().clone(),
            )
        };
        let defaults = crate::theme::SelectedSystemThemes::default();
        let result = settings.update(ctx, |settings, ctx| {
            if theme == *kind {
                settings.theme_kind.set_value(ThemeKind::default(), ctx)?;
            }
            if system.light == *kind || system.dark == *kind {
                let light = if system.light == *kind {
                    defaults.light
                } else {
                    system.light
                };
                let dark = if system.dark == *kind {
                    defaults.dark
                } else {
                    system.dark
                };
                settings
                    .selected_system_themes
                    .set_value(crate::theme::SelectedSystemThemes { light, dark }, ctx)?;
            }
            anyhow::Ok(())
        });
        if let Err(error) = result {
            log::error!("Couldn't reset the theme after deleting {kind}: {error:#}");
        }
        self.reload_themes(ctx);
        Ok(())
    }

    /// The registry of available themes.
    pub fn themes(&self) -> &WarpThemeConfig {
        &self.themes
    }

    /// Re-derives the active theme (settings + OS mode, or the transient preview) and applies it.
    /// Call this when the OS appearance changes.
    pub fn refresh_theme_state(&mut self, ctx: &mut ModelContext<Self>) {
        let new_theme = match &self.preview {
            Some(theme) => theme.clone(),
            None => {
                let theme_kind = match &self.transient_theme {
                    Some(kind) => kind.clone(),
                    None => active_theme_kind(ThemeSettings::as_ref(ctx), ctx),
                };
                self.themes.theme(&theme_kind)
            }
        };
        Appearance::handle(ctx).update(ctx, |appearance, ctx| {
            appearance.set_theme(new_theme, ctx);
        })
    }

    /// Shows `theme` without changing the saved setting (theme chooser preview).
    pub fn set_transient_theme(&mut self, theme: &ThemeKind, ctx: &mut ModelContext<Self>) {
        self.transient_theme = Some(theme.clone());
        self.refresh_theme_state(ctx);
    }

    /// Shows `theme`, a theme not saved yet, until [`Self::clear_preview_theme`]; it wins over
    /// the chooser's transient theme.
    pub fn set_preview_theme(&mut self, theme: WarpTheme, ctx: &mut ModelContext<Self>) {
        self.preview = Some(theme);
        self.refresh_theme_state(ctx);
    }

    /// Ends a preview started with [`Self::set_preview_theme`].
    pub fn clear_preview_theme(&mut self, ctx: &mut ModelContext<Self>) {
        if self.preview.take().is_some() {
            self.refresh_theme_state(ctx);
        }
    }

    /// The names of all themes (for a new theme's name not to repeat one).
    pub fn theme_names(&self) -> Vec<String> {
        self.themes
            .theme_items()
            .map(|(kind, theme)| match kind {
                ThemeKind::MattermostAccount => theme.name().unwrap_or_default(),
                kind => kind.to_string(),
            })
            .collect()
    }

    /// Ends a preview started with [`Self::set_transient_theme`].
    pub fn clear_transient_theme(&mut self, ctx: &mut ModelContext<Self>) {
        self.transient_theme = None;
        self.refresh_theme_state(ctx);
    }
}

#[derive(Clone, Copy, Debug)]
pub enum AppearanceManagerEvent {
    /// The set of available themes changed.
    ThemesChanged,
}

impl Entity for AppearanceManager {
    type Event = AppearanceManagerEvent;
}

impl SingletonEntity for AppearanceManager {}

/// Loads the bundled fonts and registers the [`Appearance`] and [`AppearanceManager`]
/// singletons, and the model that applies the zoom and the monospace font
/// ([`crate::display`]). [`ThemeSettings`] and [`crate::display::DisplaySettings`] must be
/// registered first.
pub fn register(assets: &dyn AssetProvider, ctx: &mut AppContext) -> Result<()> {
    let monospace = load_font_family(
        assets,
        "Hack",
        &[
            "bundled/fonts/hack/Hack-Italic.ttf",
            "bundled/fonts/hack/Hack-Bold.ttf",
            "bundled/fonts/hack/Hack-Regular.ttf",
            "bundled/fonts/hack/Hack-BoldItalic.ttf",
        ],
        ctx,
    )?;
    let ui = load_ui_font_family(assets, ctx)?;
    let password = load_font_family(
        assets,
        "PasswordCircle",
        &["bundled/fonts/password.ttf"],
        ctx,
    )?;

    let themes = load_theme_configs(&warp_core::paths::themes_dir());
    let theme = themes.theme(&active_theme_kind(ThemeSettings::as_ref(ctx), ctx));
    let appearance = Appearance::new(
        theme,
        monospace,
        DEFAULT_MONOSPACE_FONT_SIZE,
        Weight::Normal,
        ui,
        DEFAULT_UI_LINE_HEIGHT_RATIO,
        monospace,
        password,
    );
    ctx.add_singleton_model(move |_| appearance);
    ctx.add_singleton_model(move |ctx| AppearanceManager::new(themes, ctx));
    ctx.add_singleton_model(crate::display::Display::new);
    Ok(())
}

fn load_ui_font_family(assets: &dyn AssetProvider, ctx: &mut AppContext) -> Result<FamilyId> {
    // Segoe UI is what Windows users expect for UI text; elsewhere use the bundled Roboto.
    #[cfg(windows)]
    {
        let segoe = warpui::fonts::Cache::handle(ctx)
            .update(ctx, |cache, _| cache.load_system_font("Segoe UI"));
        if let Ok(family) = segoe {
            return Ok(family);
        }
    }
    load_font_family(
        assets,
        "Roboto",
        &[
            "bundled/fonts/roboto/Roboto-Italic.ttf",
            "bundled/fonts/roboto/Roboto-Bold.ttf",
            "bundled/fonts/roboto/Roboto-Regular.ttf",
            "bundled/fonts/roboto/Roboto-Medium.ttf",
            "bundled/fonts/roboto/RobotoFlex-Semibold.ttf",
            "bundled/fonts/roboto/Roboto-BoldItalic.ttf",
        ],
        ctx,
    )
}

fn load_font_family(
    assets: &dyn AssetProvider,
    name: &str,
    paths: &[&str],
    ctx: &mut AppContext,
) -> Result<FamilyId> {
    let bytes = paths
        .iter()
        .map(|path| {
            assets
                .get(path)
                .map(|data| data.into_owned())
                .with_context(|| format!("missing font asset {path}"))
        })
        .collect::<Result<Vec<_>>>()?;
    warpui::fonts::Cache::handle(ctx)
        .update(ctx, |cache, _| cache.load_family_from_bytes(name, bytes))
        .map_err(|err| anyhow!("couldn't load font family {name}: {err}"))
}
