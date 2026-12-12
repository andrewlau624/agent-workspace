//! The menu bar. An item with an id is an app command: the webview carries it out
//! (the `menu` event, `App.tsx`), so a key works the same from the menu and from the page.
use tauri::menu::{MenuBuilder, MenuItemBuilder, SubmenuBuilder};
use tauri::{App, Emitter};

pub fn init(app: &App) -> tauri::Result<()> {
    let item = |id: &str, text: &str, keys: &str| MenuItemBuilder::with_id(id, text).accelerator(keys).build(app);
    let cockpit = SubmenuBuilder::new(app, "Agent Cockpit")
        .about(None)
        .separator()
        .item(&item("settings", "Settings…", "CmdOrCtrl+,")?)
        .separator()
        .services()
        .separator()
        .hide()
        .hide_others()
        .show_all()
        .separator()
        .quit()
        .build()?;
    let file = SubmenuBuilder::new(app, "File")
        .item(&item("new-chat", "New Session", "CmdOrCtrl+N")?)
        .item(&item("new-session", "New Session in Project", "CmdOrCtrl+T")?)
        .item(&item("new-project", "New Project", "CmdOrCtrl+Shift+N")?)
        .item(&item("open-folder", "Open Folder…", "CmdOrCtrl+O")?)
        .separator()
        .item(&item("close-tab", "Close Tab", "CmdOrCtrl+W")?)
        .item(&item("reopen-tab", "Reopen Closed Tab", "CmdOrCtrl+Shift+T")?)
        .build()?;
    let edit = SubmenuBuilder::new(app, "Edit")
        .undo()
        .redo()
        .separator()
        .cut()
        .copy()
        .paste()
        .select_all()
        .separator()
        .item(&item("search", "Find…", "CmdOrCtrl+F")?)
        .build()?;
    let view = SubmenuBuilder::new(app, "View")
        .item(&item("toggle-sidebar", "Toggle Sidebar", "CmdOrCtrl+B")?)
        .separator()
        .item(&item("back", "Back", "CmdOrCtrl+[")?)
        .item(&item("forward", "Forward", "CmdOrCtrl+]")?)
        .separator()
        .item(&item("needs-you", "Go to What Needs You", "CmdOrCtrl+Shift+I")?)
        .item(&item("needs-you-next", "Next Place That Needs You", "Alt+CmdOrCtrl+Down")?)
        .item(&item("needs-you-previous", "Previous Place That Needs You", "Alt+CmdOrCtrl+Up")?)
        .separator()
        .fullscreen()
        .build()?;
    let window = SubmenuBuilder::new(app, "Window").minimize().maximize().build()?;
    app.set_menu(MenuBuilder::new(app).items(&[&cockpit, &file, &edit, &view, &window]).build()?)?;
    app.on_menu_event(|app, event| {
        let _ = app.emit("menu", event.id().0.as_str());
    });
    Ok(())
}
