mod app_run;
mod app_setup;
mod command;
mod event;
mod github_isf;
mod prelude;

pub fn run() {
    tauri::Builder::default()
        .setup(crate::app_setup::app_setup)
        .invoke_handler(generate_handler!())
        .build(tauri::generate_context!())
        .unwrap()
        .run(crate::app_run::app_run);
}
