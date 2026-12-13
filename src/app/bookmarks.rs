//! The bookmarks bar in the window: measuring its chips, what clicks on it do, and its menus;
//! and what is posted to `drift://bookmarks` (ADR 0011).

use tracing::debug;

use super::{App, Menu, WindowAction};
use crate::{
    browser::{commands::Command, dispatcher::BookmarksPost, settings_page::Changes},
    models::{RectF, TabId},
    platform::{self, window::MenuItem},
    services::bookmarks::{Bookmark, Snapshot},
    tabs::manager::BOOKMARKS_URL,
    ui::{bookmark_bar::chip_width, bookmarks_page, chrome::BarInput, chrome::ChromeHit, layout},
};

/// Longer titles are cut in menus.
const MENU_LABEL_CHARS: usize = 80;
/// Bar chips measured (DirectWrite, on the UI thread). The narrowest chip is 32 DIPs, so more never
/// fit on a screen; the rest go behind » like any that don't fit.
const MAX_BAR_CHIPS: usize = 300;
const HIDE_BAR: &str = "Hide bookmarks bar\tCtrl+Shift+B";

impl App {
    /// A new snapshot from the service worker.
    pub(super) fn on_bookmarks(&mut self, snapshot: Snapshot) {
        self.chrome.set_bar_icons(&snapshot.icons);
        self.bar_chips = snapshot
            .bar
            .children
            .iter()
            .take(MAX_BAR_CHIPS)
            .map(|b| chip_width(self.chrome.measure_bar_title(&b.title)))
            .collect();
        self.other_chip = (!snapshot.other.children.is_empty())
            .then(|| chip_width(self.chrome.measure_bar_title(&snapshot.other.title)));
        self.browser.set_bookmarks(snapshot);
        self.invalidate_chrome();
        // Open bookmarks pages show every change, wherever it came from (star, bar, page).
        let pages: Vec<TabId> = self
            .browser
            .tabs()
            .iter()
            .filter(|t| t.url == BOOKMARKS_URL && t.lifecycle.has_view())
            .map(|t| t.id)
            .collect();
        for tab in pages {
            self.post_to_bookmarks_page(tab, BookmarksPost::Tree);
        }
    }

    pub(super) fn post_to_bookmarks_page(&mut self, tab: TabId, post: BookmarksPost) {
        let json = match post {
            BookmarksPost::Tree => bookmarks_page::tree_json(self.browser.bookmarks()),
            BookmarksPost::Rejected => bookmarks_page::rejected_json(),
        };
        self.post_bookmarks_json(tab, &json);
    }

    /// Posts to the bookmarks page in `tab`; the engine checks it still shows that page.
    pub(super) fn post_bookmarks_json(&mut self, tab: TabId, json: &str) {
        match self.browser.post_json(tab, BOOKMARKS_URL, json) {
            Ok(true) => {}
            Ok(false) => debug!(?tab, "bookmarks page message dropped: page left"),
            Err(e) => debug!(?tab, error = %e, "bookmarks page message dropped"),
        }
    }

    /// The bar's chips for the layout, while the bar is shown.
    pub(super) fn bar_input(&self) -> Option<BarInput<'_>> {
        self.settings.show_bookmark_bar.then_some(BarInput {
            chips: &self.bar_chips,
            other: self.other_chip,
        })
    }

    /// Ctrl+Shift+B: shows or hides the bar, saves the choice, and moves the page.
    pub(super) fn toggle_bookmark_bar(&mut self) {
        self.change_settings(Changes {
            show_bookmark_bar: Some(!self.settings.show_bookmark_bar),
            ..Changes::default()
        });
    }

    /// A click on the bar: a page opens (in a new tab with Ctrl), a folder or » shows its menu.
    pub(super) fn activate_bar(&mut self, hit: ChromeHit) {
        let Some(snapshot) = self.browser.bookmarks() else {
            return;
        };
        let bar = self.chrome_layout().bar;
        let (nodes, anchor) = match hit {
            ChromeHit::BarItem(index) => {
                let Some(bookmark) = snapshot.bar.children.get(index) else {
                    return;
                };
                if let Some(url) = &bookmark.url {
                    let new_tab = platform::keyboard::chord(0).ctrl;
                    let url = url.clone();
                    self.execute(Command::OpenBookmark { url, new_tab });
                    return;
                }
                let slot = bar.and_then(|b| b.items.into_iter().find(|s| s.index == index));
                (&bookmark.children[..], slot.map(|s| s.rect))
            }
            ChromeHit::BarOverflow => {
                let Some(bar) = bar else {
                    return;
                };
                let shown = bar.items.len().min(snapshot.bar.children.len());
                (&snapshot.bar.children[shown..], bar.overflow)
            }
            ChromeHit::BarOther => (
                &snapshot.other.children[..],
                bar.and_then(|b| b.other).map(|s| s.rect),
            ),
            _ => return,
        };
        let Some(anchor) = anchor else {
            return;
        };
        let menu = bookmarks_menu(nodes);
        self.menu_below(menu, anchor);
    }

    /// Middle-click on a page on the bar opens it in a new tab.
    pub(super) fn bar_middle_click(&mut self, hit: ChromeHit) {
        if let ChromeHit::BarItem(index) = hit
            && let Some(url) = self
                .browser
                .bookmarks()
                .and_then(|s| s.bar.children.get(index))
                .and_then(|b| b.url.clone())
        {
            self.execute(Command::OpenBookmark { url, new_tab: true });
        }
    }

    /// Right-click on the bar: a page's menu, or just "Hide bookmarks bar". Returns `false` if
    /// the point isn't on the bar.
    pub(super) fn bar_context_menu(&mut self, x: i32, y: i32) -> bool {
        let s = self.dip_scale();
        let on_bar = self
            .chrome_layout()
            .bar
            .is_some_and(|b| b.row.contains(x as f32 * s, y as f32 * s));
        if !on_bar {
            return false;
        }
        let page = match self.chrome_hit(x, y) {
            Some(ChromeHit::BarItem(index)) => self
                .browser
                .bookmarks()
                .and_then(|s| s.bar.children.get(index))
                .filter(|b| !b.is_folder())
                .cloned(),
            _ => None,
        };
        let mut menu = Menu::default();
        if let Some(Bookmark {
            id, url: Some(url), ..
        }) = page
        {
            menu = menu
                .item(
                    "Open",
                    Command::OpenBookmark {
                        url: url.clone(),
                        new_tab: false,
                    },
                    true,
                )
                .item(
                    "Open in new tab",
                    Command::OpenBookmark { url, new_tab: true },
                    true,
                )
                .separator()
                .item("Delete", Command::DeleteBookmark(id), true)
                .separator();
        }
        let menu = menu
            .item("Bookmark manager", Command::OpenBookmarks, true)
            .item(HIDE_BAR, Command::ToggleBookmarkBar, true);
        self.queue(WindowAction::Menu {
            menu,
            anchor: (x, y),
            right_align: false,
        });
        true
    }

    fn menu_below(&mut self, menu: Menu, rect: RectF) {
        let r = layout::to_physical(rect, self.dpi());
        self.queue(WindowAction::Menu {
            menu,
            anchor: (r.x, r.bottom()),
            right_align: false,
        });
    }
}

/// A menu of bookmarks: pages open in the active tab, folders are submenus.
fn bookmarks_menu(nodes: &[Bookmark]) -> Menu {
    let mut menu = Menu::default();
    menu.items = bookmark_items(&mut menu, nodes);
    menu
}

fn bookmark_items(menu: &mut Menu, nodes: &[Bookmark]) -> Vec<MenuItem> {
    if nodes.is_empty() {
        // Id 0 is never returned as a choice, and the entry is disabled anyway.
        return vec![MenuItem::Item {
            id: 0,
            label: "(empty)".into(),
            enabled: false,
        }];
    }
    nodes
        .iter()
        .map(|node| match &node.url {
            Some(url) => {
                let label = menu_label(if node.title.is_empty() {
                    url
                } else {
                    &node.title
                });
                let id = menu.add_command(Command::OpenBookmark {
                    url: url.clone(),
                    new_tab: false,
                });
                MenuItem::Item {
                    id,
                    label,
                    enabled: true,
                }
            }
            None => MenuItem::Submenu {
                label: menu_label(&node.title),
                items: bookmark_items(menu, &node.children),
            },
        })
        .collect()
}

/// A title as a menu label: `&` would underline the next letter and a tab would start the
/// shortcut column.
fn menu_label(title: &str) -> String {
    let mut label: String = title
        .chars()
        .take(MENU_LABEL_CHARS)
        .map(|c| if c == '\t' { ' ' } else { c })
        .collect();
    if title.chars().count() > MENU_LABEL_CHARS {
        label.push('…');
    }
    label.replace('&', "&&")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(id: i64, title: &str) -> Bookmark {
        Bookmark {
            id,
            title: title.into(),
            url: Some(format!("https://{id}.test/")),
            children: Vec::new(),
        }
    }

    #[test]
    fn folders_become_submenus_and_pages_open_in_the_active_tab() {
        let folder = Bookmark {
            id: 10,
            title: "Work".into(),
            url: None,
            children: vec![page(11, "Spec")],
        };
        let empty = Bookmark {
            id: 12,
            title: "Empty".into(),
            url: None,
            children: Vec::new(),
        };
        let menu = bookmarks_menu(&[page(1, "A & B"), folder, empty]);
        let [
            MenuItem::Item { id: a, label, .. },
            MenuItem::Submenu { items: work, .. },
            MenuItem::Submenu { items: none, .. },
        ] = menu.items.as_slice()
        else {
            panic!("unexpected menu: {:?}", menu.items);
        };
        assert_eq!(label, "A && B");
        let [MenuItem::Item { id: spec, .. }] = work.as_slice() else {
            panic!("one page in the folder");
        };
        assert!(matches!(
            none.as_slice(),
            [MenuItem::Item { enabled: false, .. }]
        ));
        assert_eq!(
            menu.command(*a),
            Some(Command::OpenBookmark {
                url: "https://1.test/".into(),
                new_tab: false
            })
        );
        assert_eq!(
            menu.command(*spec),
            Some(Command::OpenBookmark {
                url: "https://11.test/".into(),
                new_tab: false
            })
        );
    }

    #[test]
    fn long_titles_are_cut_and_tabs_removed() {
        let label = menu_label(&format!("a\tb{}", "x".repeat(100)));
        assert!(label.starts_with("a b"));
        assert_eq!(label.chars().count(), MENU_LABEL_CHARS + 1);
        assert!(label.ends_with('…'));
    }
}
