// SPDX-License-Identifier: AGPL-3.0-only

use ml_themes::{AppearanceManager, ThemeSettings, WarpThemeConfig};
use warpui::elements::Empty;
use warpui::platform::WindowStyle;
use warpui::{App, ModelHandle};
use warpui_extras::user_preferences::in_memory::InMemoryPreferences;

use super::*;
use crate::ViewPane;

fn initialize_app(app: &mut App) {
    app.add_singleton_model(|_| {
        settings::PublicPreferences::new(Box::<InMemoryPreferences>::default())
    });
    app.add_singleton_model(|_| {
        settings::PrivatePreferences::new(Box::<InMemoryPreferences>::default())
    });
    app.add_singleton_model(|_| settings::SettingsManager::default());
    app.update(ThemeSettings::register);
    app.update(ml_themes::display::DisplaySettings::register);
    app.add_singleton_model(|_| Appearance::mock());
    app.add_singleton_model(|ctx| AppearanceManager::new(WarpThemeConfig::new(), ctx));
    app.update(ml_editor::init);
    app.update(ml_themes::theme_chooser::init);
    app.update(init);
}

/// Stands in for the Settings view.
struct Page;

impl Entity for Page {
    type Event = ();
}

impl View for Page {
    fn ui_name() -> &'static str {
        "Page"
    }

    fn render(&self, _: &AppContext) -> Box<dyn Element> {
        Empty::new().finish()
    }
}

impl TypedActionView for Page {
    type Action = ();
}

#[derive(Default)]
struct Events(Vec<WorkspaceEvent>);

impl Entity for Events {
    type Event = ();
}

fn add_workspace(app: &mut App) -> (ViewHandle<Workspace>, ModelHandle<Events>) {
    let workspace = app.add_window(WindowStyle::NotStealFocus, Workspace::new).1;
    let events = app.add_model(|ctx| {
        ctx.subscribe_to_view(&workspace, |events: &mut Events, _, event, _| {
            events.0.push(event.clone())
        });
        Events::default()
    });
    let spec = |title: &str| TabSpec {
        title: title.to_owned(),
        leading: TabLeading::None,
        badge: TabBadge::None,
        unread: false,
        pinned: false,
        typing: false,
        tooltip: String::new(),
    };
    workspace.update(app, |workspace, ctx| {
        workspace.set_tabs(vec![spec("one"), spec("two")], Some(0), ctx)
    });
    (workspace, events)
}

fn open_settings(app: &mut App, workspace: &ViewHandle<Workspace>, show: bool) {
    let page = workspace.update(app, |_, ctx| ctx.add_typed_action_view(|_| Page));
    workspace.update(app, |workspace, ctx| {
        workspace.open_settings_tab(Box::new(ViewPane(page)), show, ctx)
    });
}

fn act(app: &mut App, workspace: &ViewHandle<Workspace>, action: WorkspaceAction) {
    workspace.update(app, |workspace, ctx| workspace.handle_action(&action, ctx));
}

fn taken(app: &mut App, events: &ModelHandle<Events>) -> Vec<WorkspaceEvent> {
    events.update(app, |events, _| std::mem::take(&mut events.0))
}

#[test]
fn ctrl_comma_and_the_menu_ask_the_owner_for_the_settings() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let (workspace, events) = add_workspace(&mut app);
        act(&mut app, &workspace, WorkspaceAction::OpenSettings);
        act(&mut app, &workspace, WorkspaceAction::OpenSettingsMenu);
        assert!(workspace.read(&app, |workspace, _| workspace.settings_menu.is_some()));
        act(
            &mut app,
            &workspace,
            WorkspaceAction::SettingsMenu(SettingsMenuItem::Settings),
        );
        assert!(workspace.read(&app, |workspace, _| workspace.settings_menu.is_none()));
        assert_eq!(
            taken(&mut app, &events),
            [WorkspaceEvent::OpenSettings, WorkspaceEvent::OpenSettings]
        );

        // Themes opens the chooser itself.
        act(&mut app, &workspace, WorkspaceAction::OpenSettingsMenu);
        act(
            &mut app,
            &workspace,
            WorkspaceAction::SettingsMenu(SettingsMenuItem::Themes),
        );
        assert!(workspace.read(&app, |workspace, _| workspace.theme_chooser_open));
        assert!(taken(&mut app, &events).is_empty());
    });
}

#[test]
fn the_settings_tab_follows_the_chat_tabs_and_takes_its_turn() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let (workspace, events) = add_workspace(&mut app);
        let shown = |app: &App| workspace.read(app, |workspace, _| workspace.is_settings_shown());

        // Added without showing it (another account's window), then shown.
        open_settings(&mut app, &workspace, false);
        assert!(workspace.read(&app, |workspace, _| workspace.has_settings_tab()));
        assert!(!shown(&app));
        act(&mut app, &workspace, WorkspaceAction::ShowSettingsTab);
        assert!(shown(&app));

        // A chat tab hides it; it stays open.
        act(&mut app, &workspace, WorkspaceAction::ActivateTab(1));
        assert!(!shown(&app));
        assert_eq!(taken(&mut app, &events), [WorkspaceEvent::ActivateTab(1)]);

        // Ctrl+Tab from the last chat tab reaches it, and from it the first chat tab;
        // Ctrl+Shift+Tab from the first chat tab comes back to it. (The owner makes the
        // activated tab the active one.)
        let set_active = |app: &mut App, active| {
            workspace.update(app, |workspace, ctx| {
                let tabs = workspace.tabs.iter().map(|tab| tab.spec.clone()).collect();
                workspace.set_tabs(tabs, Some(active), ctx)
            })
        };
        set_active(&mut app, 1);
        act(&mut app, &workspace, WorkspaceAction::ActivateNextTab);
        assert!(shown(&app));
        act(&mut app, &workspace, WorkspaceAction::ActivateNextTab);
        assert!(!shown(&app));
        assert_eq!(taken(&mut app, &events), [WorkspaceEvent::ActivateTab(0)]);
        set_active(&mut app, 0);
        act(&mut app, &workspace, WorkspaceAction::ActivatePrevTab);
        assert!(shown(&app));
    });
}

#[test]
fn ctrl_w_closes_the_settings_tab_while_it_is_shown() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let (workspace, events) = add_workspace(&mut app);
        open_settings(&mut app, &workspace, true);
        act(&mut app, &workspace, WorkspaceAction::CloseActiveTab);
        assert!(!workspace.read(&app, |workspace, _| workspace.has_settings_tab()));
        assert_eq!(taken(&mut app, &events), [WorkspaceEvent::SettingsClosed]);

        // Without it, Ctrl+W closes the chat tab; the close button closes the Settings tab
        // even while a chat tab is shown.
        act(&mut app, &workspace, WorkspaceAction::CloseActiveTab);
        assert_eq!(taken(&mut app, &events), [WorkspaceEvent::CloseTab(0)]);
        open_settings(&mut app, &workspace, false);
        act(&mut app, &workspace, WorkspaceAction::CloseSettingsTab);
        assert_eq!(taken(&mut app, &events), [WorkspaceEvent::SettingsClosed]);
    });
}

#[test]
fn the_settings_menu_zooms_and_stays_open() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let (workspace, _) = add_workspace(&mut app);
        let zoom = |app: &App| app.read(ml_themes::display::zoom_level);
        act(&mut app, &workspace, WorkspaceAction::OpenSettingsMenu);
        act(&mut app, &workspace, WorkspaceAction::Zoom(Some(true)));
        act(&mut app, &workspace, WorkspaceAction::Zoom(Some(true)));
        assert_eq!(zoom(&app), 125);
        assert!(workspace.read(&app, |workspace, _| workspace.settings_menu.is_some()));
        act(&mut app, &workspace, WorkspaceAction::Zoom(Some(false)));
        assert_eq!(zoom(&app), 110);
        act(&mut app, &workspace, WorkspaceAction::Zoom(None));
        assert_eq!(zoom(&app), 100);
        for _ in 0..20 {
            act(&mut app, &workspace, WorkspaceAction::Zoom(Some(false)));
        }
        assert_eq!(zoom(&app), 50);
    });
}

fn titles(app: &App, workspace: &ViewHandle<Workspace>) -> Vec<String> {
    workspace.read(app, |workspace, _| {
        workspace
            .tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| {
                let mut title = tab.spec.title.clone();
                if tab.spec.pinned {
                    title.insert(0, '^');
                }
                if workspace.active_tab == Some(index) {
                    title.push('*');
                }
                title
            })
            .collect()
    })
}

#[test]
fn tabs_move_left_and_right_within_their_group() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let (workspace, events) = add_workspace(&mut app);
        let spec = |title: &str, pinned: bool| TabSpec {
            title: title.to_owned(),
            leading: TabLeading::None,
            badge: TabBadge::None,
            unread: false,
            pinned,
            typing: false,
            tooltip: String::new(),
        };
        workspace.update(&mut app, |workspace, ctx| {
            workspace.set_tabs(
                vec![
                    spec("p", true),
                    spec("a", false),
                    spec("b", false),
                    spec("c", false),
                ],
                Some(1),
                ctx,
            )
        });
        taken(&mut app, &events);
        // Ctrl+Shift+PgDn: the active tab one place right; it stays the active one.
        act(&mut app, &workspace, WorkspaceAction::MoveActiveTab(true));
        assert_eq!(titles(&app, &workspace), ["^p", "b", "a*", "c"]);
        assert_eq!(
            taken(&mut app, &events),
            [WorkspaceEvent::MoveTab { from: 1, to: 2 }]
        );
        // Not among the pinned tabs.
        act(&mut app, &workspace, WorkspaceAction::MoveActiveTab(false));
        act(&mut app, &workspace, WorkspaceAction::MoveActiveTab(false));
        assert_eq!(titles(&app, &workspace), ["^p", "a*", "b", "c"]);
        assert_eq!(
            taken(&mut app, &events),
            [WorkspaceEvent::MoveTab { from: 2, to: 1 }]
        );
        // The menu offers what applies.
        workspace.read(&app, |workspace, _| {
            let options = workspace.menu_options(1);
            assert!(!options.left && options.right && options.tabs_right && !options.pinned);
            let options = workspace.menu_options(3);
            assert!(options.left && !options.right && !options.tabs_right);
            let options = workspace.menu_options(0);
            assert!(options.pinned && !options.left && !options.right && options.tabs_right);
        });
        act(
            &mut app,
            &workspace,
            WorkspaceAction::TabMenu {
                index: 3,
                item: TabMenuItem::MoveLeft,
            },
        );
        assert_eq!(titles(&app, &workspace), ["^p", "a*", "c", "b"]);
        act(
            &mut app,
            &workspace,
            WorkspaceAction::TabMenu {
                index: 1,
                item: TabMenuItem::CloseToRight,
            },
        );
        assert_eq!(
            taken(&mut app, &events),
            [
                WorkspaceEvent::MoveTab { from: 3, to: 2 },
                WorkspaceEvent::CloseTabsToRight(1)
            ]
        );
    });
}

fn three_tabs(app: &mut App, workspace: &ViewHandle<Workspace>, events: &ModelHandle<Events>) {
    let spec = |title: &str| TabSpec {
        title: title.to_owned(),
        leading: TabLeading::None,
        badge: TabBadge::None,
        unread: false,
        pinned: false,
        typing: false,
        tooltip: String::new(),
    };
    workspace.update(app, |workspace, ctx| {
        workspace.set_tabs(vec![spec("a"), spec("b"), spec("c")], Some(0), ctx);
        // Shown last: a, then c, then b.
        workspace.set_recent(vec![0, 2, 1]);
    });
    taken(app, events);
}

#[test]
fn ctrl_tab_goes_through_the_recent_tabs_until_ctrl_is_let_go() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let (workspace, events) = add_workspace(&mut app);
        three_tabs(&mut app, &workspace, &events);
        let cycle = |app: &App| {
            workspace.read(app, |workspace, _| {
                workspace
                    .tab_cycle
                    .as_ref()
                    .map(|cycle| cycle.order[cycle.selected])
            })
        };
        // The first press picks the tab shown before this one; nothing shows yet.
        act(&mut app, &workspace, WorkspaceAction::CycleTab(true));
        assert_eq!(cycle(&app), Some(2));
        assert!(taken(&mut app, &events).is_empty());
        act(&mut app, &workspace, WorkspaceAction::CycleTab(true));
        assert_eq!(cycle(&app), Some(1));
        act(&mut app, &workspace, WorkspaceAction::CycleTab(false));
        assert_eq!(cycle(&app), Some(2));
        // Ctrl let go: that tab shows.
        act(&mut app, &workspace, WorkspaceAction::FinishTabCycle(true));
        assert_eq!(cycle(&app), None);
        assert_eq!(taken(&mut app, &events), [WorkspaceEvent::ActivateTab(2)]);
        // Esc: nothing changes.
        act(&mut app, &workspace, WorkspaceAction::CycleTab(false));
        assert_eq!(cycle(&app), Some(1));
        act(&mut app, &workspace, WorkspaceAction::FinishTabCycle(false));
        assert!(taken(&mut app, &events).is_empty());
        // "Next tab": Ctrl+Tab steps right at once.
        app.update(|ctx| {
            TabSettings::handle(ctx).update(ctx, |tabs, ctx| {
                tabs.ctrl_tab
                    .set_value(crate::tab_settings::CtrlTabBehavior::NextTab, ctx)
                    .unwrap()
            })
        });
        act(&mut app, &workspace, WorkspaceAction::CycleTab(true));
        assert_eq!(cycle(&app), None);
        assert_eq!(taken(&mut app, &events), [WorkspaceEvent::ActivateTab(1)]);
    });
}

#[test]
fn a_tab_is_renamed_in_place() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let (workspace, events) = add_workspace(&mut app);
        three_tabs(&mut app, &workspace, &events);
        act(
            &mut app,
            &workspace,
            WorkspaceAction::TabMenu {
                index: 1,
                item: TabMenuItem::Rename,
            },
        );
        let editor = workspace.read(&app, |workspace, _| {
            workspace
                .rename
                .as_ref()
                .map(|(index, editor)| (*index, editor.clone()))
        });
        let (index, editor) = editor.expect("a field");
        assert_eq!(index, 1);
        assert_eq!(
            editor.read(&app, |editor, ctx| editor.buffer_text(ctx)),
            "b"
        );
        editor.update(&mut app, |editor, ctx| {
            editor.system_reset_buffer_text("Releases", ctx);
            editor.handle_action(&ml_editor::EditorAction::Enter, ctx);
        });
        assert_eq!(
            taken(&mut app, &events),
            [WorkspaceEvent::RenameTab {
                index: 1,
                title: "Releases".to_owned()
            }]
        );
        assert!(workspace.read(&app, |workspace, _| workspace.rename.is_none()));
    });
}

/// Two pages side by side as the active tab's panes, the second focused.
fn split_in_two(app: &mut App, workspace: &ViewHandle<Workspace>) {
    let first = workspace.update(app, |_, ctx| ctx.add_typed_action_view(|_| Page));
    let second = workspace.update(app, |_, ctx| ctx.add_typed_action_view(|_| Page));
    let mut layout = PaneNode::Leaf(0);
    layout.split(&0, 1, Direction::Right);
    workspace.update(app, |workspace, ctx| {
        workspace.set_panes(
            layout,
            vec![Box::new(ViewPane(first)), Box::new(ViewPane(second))],
            1,
            ctx,
        )
    });
}

#[test]
fn the_panes_report_focus_splits_closes_and_resizes() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let (workspace, events) = add_workspace(&mut app);
        split_in_two(&mut app, &workspace);
        act(&mut app, &workspace, WorkspaceAction::FocusPane(0));
        // Clicking the focused pane again says nothing.
        act(&mut app, &workspace, WorkspaceAction::FocusPane(0));
        act(
            &mut app,
            &workspace,
            WorkspaceAction::NavigatePane(Direction::Right),
        );
        act(
            &mut app,
            &workspace,
            WorkspaceAction::NavigatePane(Direction::Right),
        );
        act(
            &mut app,
            &workspace,
            WorkspaceAction::SplitPane(Direction::Down),
        );
        act(&mut app, &workspace, WorkspaceAction::ClosePane);
        let divider = DividerId {
            branch: 0,
            index: 0,
        };
        act(
            &mut app,
            &workspace,
            WorkspaceAction::ResetPaneSizes(divider),
        );
        assert_eq!(
            taken(&mut app, &events),
            [
                WorkspaceEvent::PaneFocused(0),
                WorkspaceEvent::PaneFocused(1),
                WorkspaceEvent::SplitPane(Direction::Down),
                WorkspaceEvent::ClosePane,
                WorkspaceEvent::PanesResized,
            ]
        );
        assert_eq!(
            workspace.read(&app, |workspace, _| workspace.pane_flexes()),
            [1., 1.]
        );
        // A drag reports the sizes when let go.
        act(
            &mut app,
            &workspace,
            WorkspaceAction::StartDragPaneDivider {
                divider,
                axis: Axis::Row,
                at: pathfinder_geometry::vector::Vector2F::zero(),
            },
        );
        act(&mut app, &workspace, WorkspaceAction::DropPaneDivider);
        assert_eq!(taken(&mut app, &events), [WorkspaceEvent::PanesResized]);

        // Maximized, the focused pane fills the tab, until toggled again.
        act(&mut app, &workspace, WorkspaceAction::ToggleMaximizePane);
        assert!(workspace.read(&app, |workspace, _| workspace.content.is_maximized()));
        act(&mut app, &workspace, WorkspaceAction::ToggleMaximizePane);
        assert!(!workspace.read(&app, |workspace, _| workspace.content.is_maximized()));

        // Pane keys do nothing while the Settings tab is shown.
        taken(&mut app, &events);
        open_settings(&mut app, &workspace, true);
        act(
            &mut app,
            &workspace,
            WorkspaceAction::SplitPane(Direction::Right),
        );
        act(&mut app, &workspace, WorkspaceAction::ClosePane);
        assert!(taken(&mut app, &events).is_empty());
    });
}

#[test]
fn the_tab_menu_offers_the_panes_of_the_active_tab_and_beside_for_the_others() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let (workspace, events) = add_workspace(&mut app);
        let options = |app: &App, index| workspace.read(app, |w, _| w.menu_options(index));
        // One pane: it splits; another tab can open beside it.
        let active = options(&app, 0);
        assert!(active.active && !active.split && !active.beside);
        assert!(options(&app, 1).beside && !options(&app, 1).active);
        split_in_two(&mut app, &workspace);
        assert!(options(&app, 0).split);
        let menu = |item| WorkspaceAction::TabMenu { index: 0, item };
        act(&mut app, &workspace, menu(TabMenuItem::ToggleMaximize));
        assert!(options(&app, 0).maximized);
        act(&mut app, &workspace, menu(TabMenuItem::ToggleMaximize));
        assert!(!options(&app, 0).maximized);
        act(&mut app, &workspace, menu(TabMenuItem::MovePaneOut));
        act(&mut app, &workspace, menu(TabMenuItem::ClosePane));
        act(
            &mut app,
            &workspace,
            WorkspaceAction::TabMenu {
                index: 1,
                item: TabMenuItem::OpenBeside,
            },
        );
        assert_eq!(
            taken(&mut app, &events),
            [
                WorkspaceEvent::MovePaneOut,
                WorkspaceEvent::ClosePane,
                WorkspaceEvent::OpenBeside(1),
            ]
        );
        // While Settings shows, no chat tab is active: nothing to split or open beside.
        open_settings(&mut app, &workspace, true);
        assert!(!options(&app, 0).active && !options(&app, 1).beside);
    });
}
