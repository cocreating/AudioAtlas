pub mod audio_stream;
pub mod catalog;
mod commands;
pub mod jobs;
pub mod playback;
pub mod waveform;

use std::sync::{atomic::AtomicBool, Arc};
use tauri::{Emitter, Manager};

pub struct AppState {
    pub catalog: catalog::Catalog,
    pub jobs: jobs::JobRunner,
    pub playback: playback::Playback,
    pub waveforms: waveform::Waveforms,
    pub exporting: Arc<AtomicBool>,
    pub cancel_export: Arc<AtomicBool>,
    pub startup_issue: Option<String>,
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let directory = app.path().app_data_dir()?;
            std::fs::create_dir_all(&directory)?;
            let startup_issue = match catalog::Catalog::apply_pending_restore(&directory) {
                Ok(_) => None,
                Err(error) => {
                    let pending = directory.join("catalog-restore-pending.sqlite");
                    if pending.exists() {
                        let rejected = directory.join(format!(
                            "catalog-restore-rejected-{}.sqlite",
                            uuid::Uuid::new_v4()
                        ));
                        let _ = std::fs::rename(pending, rejected);
                    }
                    Some(format!("No se aplicó la restauración: {error}"))
                }
            };
            let catalog = catalog::Catalog::open(directory.join("catalog.sqlite"))
                .map_err(|e| std::io::Error::other(e.to_string()))?;
            let handle = app.handle().clone();
            let runner = jobs::JobRunner::start(catalog.clone(), move |event| match event {
                jobs::JobEvent::Progress(progress) => {
                    let _ = handle.emit("scan-progress", progress);
                }
                jobs::JobEvent::Error(error) => {
                    let _ = handle.emit("scan-error", error);
                }
                jobs::JobEvent::Finished => {
                    let _ = handle.emit("scan-finished", ());
                }
                jobs::JobEvent::Updated => {
                    let _ = handle.emit("jobs-updated", ());
                }
            });
            app.manage(AppState {
                catalog,
                jobs: runner,
                playback: playback::Playback::start(),
                waveforms: waveform::Waveforms::new(app.path().app_cache_dir()?.join("waveforms")),
                exporting: Arc::new(AtomicBool::new(false)),
                cancel_export: Arc::new(AtomicBool::new(false)),
                startup_issue,
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::library,
            commands::choose_root,
            commands::rescan,
            commands::cancel_scan,
            commands::update_root_exclusions,
            commands::remove_root,
            commands::list_jobs,
            commands::pause_queue,
            commands::resume_queue,
            commands::retry_job,
            commands::cancel_job,
            commands::clear_finished_jobs,
            commands::annotate,
            commands::play,
            commands::transport,
            commands::player_state,
            commands::audio_devices,
            commands::add_to_tray,
            commands::remove_from_tray,
            commands::clear_tray,
            commands::export_files,
            commands::cancel_export,
            commands::drag_files,
            commands::backup_catalog,
            commands::prepare_catalog_restore,
            commands::startup_issue,
            commands::reveal,
            commands::waveform,
            commands::cancel_waveform,
            commands::create_collection,
            commands::rename_collection,
            commands::delete_collection,
            commands::add_to_collection,
            commands::remove_from_collection,
            commands::save_smart_query,
            commands::delete_smart_query,
            commands::scan_duplicates,
            commands::get_file_duplicates,
            commands::duplicate_summary
        ])
        .run(tauri::generate_context!())
        .expect("No se pudo iniciar Audio Atlas");
}
