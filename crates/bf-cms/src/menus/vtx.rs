// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_vtx_common.c
//! Der Video-Sender im Menü: ohne Sender öffnet C das Hinweis-Menü
//! `cmsx_menuVtxError` mit `VTX NOT RESPONDING` und `OR NOT CONFIGURED`
//! (src/main/cms/cms_menu_vtx_common.c:44-93). Die Menüs der Sender folgen in einer
//! eigenen Gruppe; dort steht auch, wie [`Info`] den Sender nennt.

use bf_io::osd::Text;

use crate::menu::{flag, Ctx, Entry, Flow, Kind, Menu, MenuScreen};

/// Erste Statuszeile. C: `statusLine1` aus `setStatusMessage`
/// (src/main/cms/cms_menu_vtx_common.c:47-67), ohne Sender `VTX NOT RESPONDING`.
fn say_line1(_ctx: &Ctx, out: &mut Text) {
    out.push_bytes(b"VTX NOT RESPONDING");
}

/// Zweite Statuszeile. C: `statusLine2` aus `setStatusMessage`, ohne Sender
/// `OR NOT CONFIGURED`.
fn say_line2(_ctx: &Ctx, out: &mut Text) {
    out.push_bytes(b"OR NOT CONFIGURED");
}

/// C: `cmsx_menuVtxError` mit `vtxErrorMenuEntries`
/// (src/main/cms/cms_menu_vtx_common.c:70-90). Die Statuszeilen stehen in C in Puffern,
/// die `setStatusMessage` beim Öffnen füllt; ohne Sender sind es hier feste Texte, die
/// beim Zeichnen entstehen, darum entfällt `on_enter`. Der leere Text der ersten beiden
/// Zeilen ist Absicht: C schreibt den Puffer mit `OME_Label` ab Spalte
/// `leftMenuColumn + 1 + strlen(p->text)`, also eine Spalte hinter dem leeren Text.
pub static ERROR: Menu = Menu {
    on_enter: None,
    on_exit: None,
    on_update: None,
    entries: &[
        Entry::new("", Kind::Label(Some(say_line1))).with(flag::DYNAMIC),
        Entry::new("", Kind::Label(Some(say_line2))).with(flag::DYNAMIC),
        Entry::title(""),
        Entry::back(),
    ],
};

/// C: `cmsSelectVtx` (src/main/cms/cms_menu_vtx_common.c:93-136). Ohne Sender öffnet C
/// immer `cmsx_menuVtxError`; die Auswahl nach Sendertyp folgt mit den Sender-Menüs in
/// einer eigenen Gruppe.
pub fn select(_ctx: &mut Ctx, _screen: &mut dyn MenuScreen) -> Flow {
    Flow::Open(&ERROR)
}
