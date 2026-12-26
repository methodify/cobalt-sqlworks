//! The menu bar: File, Edit, Query, Results, Spark, View, Help and the command search button.

use crate::app::CobaltView;
use crate::keymap::Cmd;
use crate::kit::{icon, ph};
use cobalt_workbench::commands::{self, Command};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{h_flex, ActiveTheme as _, Sizable as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::*;

type View = WeakEntity<CobaltView>;

/// One menu entry: the command's label, its key binding shown from the `Cmd` action, a click runs it.
fn item(w: &View, c: Command) -> PopupMenuItem {
    let w = w.clone();
    let label = commands::info(c).label;
    let entry = match c {
        Command::SaveCompletionReport => crate::kit::tip_item(label, "Saves the query text, the cursor position, and the last suggestions as a JSON file in Cobalt's data folder, so you can attach it to an issue. Nothing is sent anywhere.", false),
        _ => PopupMenuItem::new(label),
    };
    entry.action(Box::new(Cmd(c))).on_click(move |_, window, cx| {
        let _ = w.update(cx, |v, cx| {
            v.command(c, window, cx);
            cx.notify();
        });
    })
}

/// Add the commands in order; `None` is a separator.
fn items(mut menu: PopupMenu, w: &View, list: &[Option<Command>]) -> PopupMenu {
    for c in list {
        menu = match c {
            Some(c) => menu.item(item(w, *c)),
            None => menu.separator(),
        };
    }
    menu
}

fn top(id: &'static str, label: &'static str) -> Button {
    Button::new(id).xsmall().ghost().label(label).accessibility_label(format!("menu {}", label.to_lowercase()))
}

impl CobaltView {
    pub(crate) fn render_menu_bar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        use Command::*;
        let theme = cx.theme().clone();
        let w = cx.entity().downgrade();
        let menu = |id: &'static str, label: &'static str, list: Vec<Option<Command>>| {
            let w = w.clone();
            top(id, label).on_click(crate::kit::invoke_opens).dropdown_menu(move |m, _, _| items(m, &w, &list))
        };
        let file = menu(
            "menu-file",
            "File",
            vec![
                Some(NewQuery), Some(NewNotebook), Some(NewSparkQuery), Some(NewDaxQuery), Some(NewLocalQuery), Some(NewDashboard),
                Some(OpenFile), Some(OpenPlanFile), Some(OpenSqliteDatabase), Some(NewSqliteDatabase), Some(NewDuckDbDatabase), None,
                Some(SaveFile), Some(SaveFileAs), None,
                Some(CloseTab), Some(ReopenClosedTab), None,
                Some(ImportAdsSettings), Some(ImportConnections), Some(ExportConnections), None,
                Some(ImportFile), None,
                Some(ExportNotebookHtml), Some(ExportNotebookMarkdown), None,
                Some(Quit),
            ],
        );
        let edit = menu(
            "menu-edit",
            "Edit",
            vec![Some(Find), Some(Replace), Some(GoToLine), None, Some(ToggleLineComment), Some(ToggleBlockComment), Some(UppercaseKeywords), Some(FormatDocument), None, Some(TriggerCompletion), Some(SaveCompletionReport)],
        );
        let query = menu(
            "menu-query",
            "Query",
            vec![
                Some(RunQuery), Some(RunCurrentStatement), Some(RunToFile), Some(CancelQuery), None,
                Some(EstimatedPlan), Some(ToggleActualPlan), Some(ToggleStatistics), Some(ParseQuery), None,
                Some(ConnectTab), Some(ChangeConnection), Some(DisconnectTab), Some(BrowseAzure), None,
                Some(ExecutionOptions), None,
                Some(RunAllCells), Some(RunCellsAbove), Some(RunCellsBelow), Some(RunCellSelection),
                Some(KernelRestart), Some(KernelStop), Some(KernelLog), Some(Shadows), Some(RefreshIntelliSense),
            ],
        );
        let results = menu(
            "menu-results",
            "Results",
            vec![
                Some(CopyWithHeaders), Some(CopyHeaders), Some(CopyAsMarkdown), Some(CopyAsJson), Some(CopyAsCsv), Some(CopyAsInsert), Some(CopyAsInList), None,
                Some(SaveResultsCsv), Some(SaveResultsExcel), Some(SaveResultsJson), Some(SaveResultsXml), Some(SaveResultsMarkdown), Some(SaveResultsParquet), Some(SaveResultsArrow), Some(SaveResultsDelta), None,
                Some(SaveAsTable), Some(OpenInExcel), Some(ProfileColumns), None,
                Some(ToggleResults), Some(MaximizeResultSet), Some(ClearFilters), Some(OpenCellViewer), Some(PopOutCell), Some(PopOutResults),
            ],
        );
        let view = menu(
            "menu-view",
            "View",
            vec![
                Some(Palette), Some(ToggleSidebar), Some(ShowServers), Some(ShowHistory), Some(ShowFiles), Some(ShowFabric), Some(ShowLakehouse), None,
                Some(SplitRight), Some(SplitDown), Some(MaximizeGroup), Some(EqualizeGroups), Some(CloseGroup), Some(PopOutDashboard), None,
                Some(ToggleTheme), Some(ZoomIn), Some(ZoomOut), Some(ZoomReset), None,
                Some(ShowSettings),
            ],
        );
        let mut help = vec![Some(Welcome), Some(Documentation), Some(Changelog), Some(KeyboardShortcuts), Some(SendFeedback), Some(Diagnostics), Some(CheckForUpdates), Some(About)];
        if !self.wb.settings.features.feedback {
            help.retain(|c| *c != Some(SendFeedback));
        }
        let help = menu("menu-help", "Help", help);
        let spark = self.spark_menu(&w);
        let palette_keys = crate::keymap::shortcut_text(&self.wb.settings, Palette);
        let search = Button::new("search-commands")
            .xsmall()
            .ghost()
            .accessibility_label("search commands")
            .child(h_flex().gap_2().child(icon(ph::MAGNIFYING_GLASS)).child("Search commands").child(div().text_color(theme.muted_foreground).child(palette_keys)))
            .on_click(cx.listener(|v, _, window, cx| {
                v.wb.state.palette_just_opened = true;
                v.command(Palette, window, cx);
                cx.notify();
            }));
        h_flex()
            .id("menu-bar")
            .w_full()
            .px_1()
            .gap_0p5()
            .bg(theme.sidebar)
            .border_b_1()
            .border_color(theme.border)
            .child(file)
            .child(edit)
            .child(query)
            .child(results)
            .child(spark)
            .child(view)
            .child(help)
            .child(div().flex_1())
            .child(search)
    }

    /// The Spark menu: session state, the engine choice and the session commands that apply now.
    fn spark_menu(&self, w: &View) -> impl IntoElement {
        use Command::*;
        let s = &self.wb.state;
        let k = &s.kernel.state;
        let running = k.is_ready() || k.is_starting();
        let busy = s.kernel.busy.is_some();
        let state_label = s.kernel.state_label();
        let settings = &self.wb.settings;
        let current = cobalt_workbench::runtime::engine(settings);
        let sail = current.is_sail();
        let sail_v = cobalt_runtime::Manifest::embedded().sail.version;
        let engines = [
            (cobalt_runtime::Engine::PySpark, format!("Local Spark (JVM) · {}", settings.spark.profile)),
            (cobalt_runtime::Engine::Sail, format!("LakeSail {sail_v} · experimental, no Java")),
        ];
        let w = w.clone();
        top("menu-spark", "Spark").on_click(crate::kit::invoke_opens).dropdown_menu(move |mut m, window, cx| {
            m = m.label(format!("Session · {state_label}"));
            let (w2, engines) = (w.clone(), engines.clone());
            m = m.submenu("Engine", window, cx, move |mut sub, _, _| {
                for (e, label) in &engines {
                    let (w, key) = (w2.clone(), e.key());
                    let tip = if *e == cobalt_runtime::Engine::Sail {
                        "Sail, a Rust Spark Connect server: Spark SQL and the DataFrame API on OneLake without Java. Read-only or write-through (no sandbox), and no RDDs. notebookutils and lakehouse Files for Python work as on Local Spark."
                    } else {
                        "local-spark-mcp: a JVM Spark that matches the Fabric runtime profile, with sandbox clones, shadows, and notebookutils"
                    };
                    sub = sub.item(crate::kit::tip_item(label.clone(), tip, false).checked(*e == current).accessibility_label(format!("engine {key}")).on_click(move |_, _, cx| {
                        let _ = w.update(cx, |v, cx| {
                            v.op(|state, c| cobalt_workbench::notebook::set_engine(state, c, key), cx);
                            cx.notify();
                        });
                    }));
                }
                sub
            });
            let mut list = vec![None, Some(NewSparkQuery), Some(NewDaxQuery), Some(NewLocalQuery), Some(NewDashboard), Some(ShowLakehouse), None];
            if running {
                list.extend([Some(KernelRestart), Some(KernelStop)]);
            } else {
                list.push(Some(KernelStart));
            }
            if busy {
                list.push(Some(KernelInterrupt));
            }
            list.extend([None, Some(KernelLog)]);
            if !sail {
                list.push(Some(Shadows));
            }
            list.extend([None, Some(SparkRuntime)]);
            items(m, &w, &list)
        })
    }
}
