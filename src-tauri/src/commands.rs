use crate::{
    catalog::{
        Annotation, Catalog, Collection, DuplicateLocation, DuplicateSummary, ExportResult, Job,
        Library, Query, SmartQuery,
    },
    playback::{AudioDevice, Control, PlayerState},
    AppState,
};
use std::{
    path::PathBuf,
    sync::{atomic::Ordering, mpsc},
};
use tauri::{AppHandle, Emitter, Manager, Window};
use tauri_plugin_dialog::DialogExt;

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())?
}

fn enqueue_scan(app: &AppHandle, root_id: &str) -> Result<Job, String> {
    let job = app.state::<AppState>().jobs.enqueue_scan(root_id)?;
    let _ = app.emit("jobs-updated", ());
    Ok(job)
}

#[tauri::command]
pub async fn library(app: AppHandle, query: Query) -> Result<Library, String> {
    let state = app.state::<AppState>();
    let catalog = state.catalog.clone();
    let scanning = state.jobs.is_running();
    let queue_paused = state.jobs.is_paused();
    blocking(move || {
        let mut result = catalog.query(query).map_err(|e| e.to_string())?;
        result.scanning = scanning;
        result.queue_paused = queue_paused;
        Ok(result)
    })
    .await
}

#[tauri::command]
pub async fn choose_root(app: AppHandle) -> Result<Option<String>, String> {
    let dialog_app = app.clone();
    let root = blocking(move || {
        Ok(dialog_app
            .dialog()
            .file()
            .set_title("Añadir una fuente de audio")
            .blocking_pick_folder())
    })
    .await?;
    let Some(root) = root else { return Ok(None) };
    let path = root.into_path().map_err(|e| e.to_string())?;
    let catalog = app.state::<AppState>().catalog.clone();
    let id = blocking(move || catalog.add_root(&path).map_err(|e| e.to_string())).await?;
    enqueue_scan(&app, &id)?;
    Ok(Some(id))
}

#[tauri::command]
pub fn rescan(app: AppHandle, root_id: String) -> Result<Job, String> {
    enqueue_scan(&app, &root_id)
}

#[tauri::command]
pub fn cancel_scan(app: AppHandle) {
    app.state::<AppState>().jobs.cancel_active();
    let _ = app.emit("jobs-updated", ());
}

#[tauri::command]
pub async fn update_root_exclusions(
    app: AppHandle,
    id: String,
    exclusions: Vec<String>,
) -> Result<Vec<String>, String> {
    let catalog = app.state::<AppState>().catalog.clone();
    blocking(move || {
        catalog
            .update_root_exclusions(&id, &exclusions)
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn remove_root(app: AppHandle, id: String) -> Result<(), String> {
    let catalog = app.state::<AppState>().catalog.clone();
    blocking(move || catalog.remove_root(&id).map_err(|e| e.to_string())).await?;
    let _ = app.emit("jobs-updated", ());
    Ok(())
}

#[tauri::command]
pub async fn list_jobs(app: AppHandle) -> Result<Vec<Job>, String> {
    let jobs = app.state::<AppState>().jobs.clone();
    blocking(move || jobs.list_jobs()).await
}

#[tauri::command]
pub fn pause_queue(app: AppHandle) {
    app.state::<AppState>().jobs.pause();
    let _ = app.emit("jobs-updated", ());
}

#[tauri::command]
pub fn resume_queue(app: AppHandle) -> Result<(), String> {
    app.state::<AppState>().jobs.resume()?;
    let _ = app.emit("jobs-updated", ());
    Ok(())
}

#[tauri::command]
pub async fn retry_job(app: AppHandle, id: String) -> Result<Job, String> {
    let jobs = app.state::<AppState>().jobs.clone();
    let job = blocking(move || jobs.retry_job(&id)).await?;
    let _ = app.emit("jobs-updated", ());
    Ok(job)
}

#[tauri::command]
pub async fn cancel_job(app: AppHandle, id: String) -> Result<(), String> {
    let jobs = app.state::<AppState>().jobs.clone();
    blocking(move || jobs.cancel_job(&id)).await?;
    let _ = app.emit("jobs-updated", ());
    Ok(())
}

#[tauri::command]
pub async fn clear_finished_jobs(app: AppHandle) -> Result<usize, String> {
    let jobs = app.state::<AppState>().jobs.clone();
    let cleared = blocking(move || jobs.clear_finished()).await?;
    let _ = app.emit("jobs-updated", ());
    Ok(cleared)
}

#[tauri::command]
pub async fn annotate(app: AppHandle, id: String, annotation: Annotation) -> Result<(), String> {
    let catalog = app.state::<AppState>().catalog.clone();
    blocking(move || catalog.annotate(&id, annotation).map_err(|e| e.to_string())).await
}

#[tauri::command]
pub async fn play(app: AppHandle, id: String) -> Result<(), String> {
    let catalog = app.state::<AppState>().catalog.clone();
    let player = app.state::<AppState>().playback.clone();
    blocking(move || {
        let path = catalog.resolve(&id).map_err(|e| e.to_string())?;
        player.play(id, path)
    })
    .await
}

#[tauri::command]
pub async fn transport(app: AppHandle, control: Control) -> Result<(), String> {
    let player = app.state::<AppState>().playback.clone();
    blocking(move || player.control(control)).await
}

#[tauri::command]
pub async fn player_state(app: AppHandle) -> Result<PlayerState, String> {
    let player = app.state::<AppState>().playback.clone();
    blocking(move || player.state()).await
}

#[tauri::command]
pub async fn audio_devices() -> Result<Vec<AudioDevice>, String> {
    blocking(crate::playback::list_audio_devices).await
}

#[tauri::command]
pub async fn add_to_tray(app: AppHandle, ids: Vec<String>) -> Result<usize, String> {
    let catalog = app.state::<AppState>().catalog.clone();
    blocking(move || catalog.add_to_tray(&ids).map_err(|e| e.to_string())).await
}

#[tauri::command]
pub async fn remove_from_tray(app: AppHandle, ids: Vec<String>) -> Result<(), String> {
    let catalog = app.state::<AppState>().catalog.clone();
    blocking(move || catalog.remove_from_tray(&ids).map_err(|e| e.to_string())).await
}

#[tauri::command]
pub async fn clear_tray(app: AppHandle) -> Result<(), String> {
    let catalog = app.state::<AppState>().catalog.clone();
    blocking(move || catalog.clear_tray().map_err(|e| e.to_string())).await
}

#[tauri::command]
pub async fn export_files(
    app: AppHandle,
    ids: Vec<String>,
) -> Result<Option<ExportResult>, String> {
    let state = app.state::<AppState>();
    if state.exporting.swap(true, Ordering::SeqCst) {
        return Err("Ya hay una exportación en curso".into());
    }
    state.cancel_export.store(false, Ordering::SeqCst);
    let exporting = state.exporting.clone();
    let cancel = state.cancel_export.clone();
    let catalog = state.catalog.clone();
    let dialog_app = app.clone();
    let picked = blocking(move || {
        Ok(dialog_app
            .dialog()
            .file()
            .set_title("Elegir destino para las copias")
            .blocking_pick_folder())
    })
    .await;
    let destination = match picked {
        Ok(Some(folder)) => folder,
        Ok(None) => {
            exporting.store(false, Ordering::SeqCst);
            return Ok(None);
        }
        Err(error) => {
            exporting.store(false, Ordering::SeqCst);
            return Err(error);
        }
    };
    let path = match destination.into_path() {
        Ok(p) => p,
        Err(error) => {
            exporting.store(false, Ordering::SeqCst);
            return Err(error.to_string());
        }
    };
    let emit_app = app.clone();
    let result = blocking(move || {
        catalog
            .export_with_progress(&ids, &path, &cancel, |progress| {
                let _ = emit_app.emit("export-progress", progress);
            })
            .map(Some)
            .map_err(|e| e.to_string())
    })
    .await;
    exporting.store(false, Ordering::SeqCst);
    result
}

#[tauri::command]
pub fn cancel_export(app: AppHandle) {
    app.state::<AppState>()
        .cancel_export
        .store(true, Ordering::SeqCst);
}

pub fn resolve_drag_paths(catalog: &Catalog, ids: &[String]) -> Result<Vec<PathBuf>, String> {
    if ids.is_empty() || ids.len() > 100 {
        return Err("Selecciona entre 1 y 100 sonidos para arrastrar".into());
    }
    let mut paths = Vec::with_capacity(ids.len());
    for id in ids {
        let resolved = catalog.resolve(id).map_err(|e| e.to_string())?;
        if !paths.contains(&resolved) {
            paths.push(resolved);
        }
    }
    Ok(paths)
}

#[tauri::command]
pub async fn drag_files(app: AppHandle, window: Window, ids: Vec<String>) -> Result<(), String> {
    let catalog = app.state::<AppState>().catalog.clone();
    let paths = blocking(move || resolve_drag_paths(&catalog, &ids)).await?;
    #[cfg(target_os = "macos")]
    {
        let (tx, rx) = mpsc::channel();
        let emit_app = app.clone();
        let count = paths.len();
        app.run_on_main_thread(move || {
            let icon = drag::Image::Raw(include_bytes!("../icons/32x32.png").to_vec());
            let options = drag::Options {
                skip_animatation_on_cancel_or_failure: false,
                mode: drag::DragMode::Copy,
            };
            let started = drag::start_drag(
                &window,
                drag::DragItem::Files(paths),
                icon,
                move |result, _| {
                    let status = match result {
                        drag::DragResult::Dropped => "dropped",
                        drag::DragResult::Cancel => "canceled",
                    };
                    let _ = emit_app.emit(
                        "drag-finished",
                        serde_json::json!({ "status": status, "count": count }),
                    );
                },
                options,
            )
            .map_err(|e| format!("No se pudo iniciar el arrastre nativo: {e}"));
            let _ = tx.send(started);
        })
        .map_err(|e| e.to_string())?;
        rx.recv().map_err(|e| e.to_string())?
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (window, paths);
        Err("El arrastre nativo sólo está habilitado en macOS".into())
    }
}

#[tauri::command]
pub async fn backup_catalog(app: AppHandle) -> Result<Option<String>, String> {
    let dialog_app = app.clone();
    let destination = blocking(move || {
        Ok(dialog_app
            .dialog()
            .file()
            .set_title("Elegir carpeta para respaldar el catálogo")
            .blocking_pick_folder())
    })
    .await?;
    let Some(destination) = destination else {
        return Ok(None);
    };
    let path = destination.into_path().map_err(|e| e.to_string())?;
    let catalog = app.state::<AppState>().catalog.clone();
    blocking(move || {
        catalog
            .backup_to(&path)
            .map(|file| Some(file.to_string_lossy().into_owned()))
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn prepare_catalog_restore(app: AppHandle) -> Result<bool, String> {
    if app.state::<AppState>().jobs.is_running() {
        return Err("Espera a que termine el escaneo".into());
    }
    let dialog_app = app.clone();
    let source = blocking(move || {
        Ok(dialog_app
            .dialog()
            .file()
            .set_title("Elegir respaldo del catálogo")
            .add_filter("Catálogo SQLite", &["sqlite"])
            .blocking_pick_file())
    })
    .await?;
    let Some(source) = source else {
        return Ok(false);
    };
    let path = source.into_path().map_err(|e| e.to_string())?;
    let directory = app.path().app_data_dir().map_err(|e| e.to_string())?;
    blocking(move || {
        crate::catalog::Catalog::stage_restore(&path, &directory)
            .map(|()| true)
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub fn startup_issue(app: AppHandle) -> Option<String> {
    app.state::<AppState>().startup_issue.clone()
}

#[tauri::command]
pub async fn reveal(app: AppHandle, id: String) -> Result<(), String> {
    let catalog = app.state::<AppState>().catalog.clone();
    blocking(move || {
        let path = catalog.resolve(&id).map_err(|e| e.to_string())?;
        #[cfg(target_os = "macos")]
        {
            let status = std::process::Command::new("/usr/bin/open")
                .arg("-R")
                .arg(path)
                .status()
                .map_err(|e| e.to_string())?;
            if !status.success() {
                return Err("Finder no pudo mostrar el archivo".into());
            }
            Ok(())
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = path;
            Err("Revelar archivos sólo está implementado en macOS".into())
        }
    })
    .await
}

#[tauri::command]
pub async fn waveform(app: AppHandle, id: String) -> Result<crate::waveform::Waveform, String> {
    let ticket = app.state::<AppState>().waveforms.begin();
    blocking(move || {
        let state = app.state::<AppState>();
        let path = state.catalog.resolve(&id).map_err(|e| e.to_string())?;
        state.waveforms.get(&path, ticket)
    })
    .await
}

#[tauri::command]
pub fn cancel_waveform(app: AppHandle) {
    app.state::<AppState>().waveforms.cancel();
}

#[tauri::command]
pub async fn create_collection(
    app: AppHandle,
    name: String,
    color: Option<String>,
) -> Result<Collection, String> {
    let catalog = app.state::<AppState>().catalog.clone();
    blocking(move || {
        catalog
            .create_collection(&name, color.as_deref())
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn rename_collection(
    app: AppHandle,
    id: String,
    name: String,
    color: Option<String>,
) -> Result<(), String> {
    let catalog = app.state::<AppState>().catalog.clone();
    blocking(move || {
        catalog
            .rename_collection(&id, &name, color.as_deref())
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn delete_collection(app: AppHandle, id: String) -> Result<(), String> {
    let catalog = app.state::<AppState>().catalog.clone();
    blocking(move || catalog.delete_collection(&id).map_err(|e| e.to_string())).await
}

#[tauri::command]
pub async fn add_to_collection(
    app: AppHandle,
    collection_id: String,
    file_ids: Vec<String>,
) -> Result<usize, String> {
    let catalog = app.state::<AppState>().catalog.clone();
    blocking(move || {
        catalog
            .add_to_collection(&collection_id, &file_ids)
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn remove_from_collection(
    app: AppHandle,
    collection_id: String,
    file_ids: Vec<String>,
) -> Result<(), String> {
    let catalog = app.state::<AppState>().catalog.clone();
    blocking(move || {
        catalog
            .remove_from_collection(&collection_id, &file_ids)
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn save_smart_query(
    app: AppHandle,
    name: String,
    filter_json: String,
) -> Result<SmartQuery, String> {
    let catalog = app.state::<AppState>().catalog.clone();
    blocking(move || {
        catalog
            .save_smart_query(&name, &filter_json)
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn delete_smart_query(app: AppHandle, id: String) -> Result<(), String> {
    let catalog = app.state::<AppState>().catalog.clone();
    blocking(move || catalog.delete_smart_query(&id).map_err(|e| e.to_string())).await
}

#[tauri::command]
pub async fn scan_duplicates(app: AppHandle) -> Result<DuplicateSummary, String> {
    let catalog = app.state::<AppState>().catalog.clone();
    blocking(move || {
        catalog.index_duplicates().map_err(|e| e.to_string())?;
        catalog.duplicate_summary().map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn get_file_duplicates(
    app: AppHandle,
    file_id: String,
) -> Result<Vec<DuplicateLocation>, String> {
    let catalog = app.state::<AppState>().catalog.clone();
    blocking(move || {
        catalog
            .get_file_duplicates(&file_id)
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn duplicate_summary(app: AppHandle) -> Result<DuplicateSummary, String> {
    let catalog = app.state::<AppState>().catalog.clone();
    blocking(move || catalog.duplicate_summary().map_err(|e| e.to_string())).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, sync::atomic::AtomicBool};

    #[test]
    fn resolve_drag_paths_enforces_authorized_roots_limits_and_dedup() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("authorized");
        fs::create_dir(&root).unwrap();
        let wav_path = root.join("sample.wav");
        let mut w = hound::WavWriter::create(
            &wav_path,
            hound::WavSpec {
                channels: 1,
                sample_rate: 8000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        for _ in 0..800 {
            w.write_sample(0i16).unwrap();
        }
        w.finalize().unwrap();

        let catalog = Catalog::open(temp.path().join("catalog.sqlite")).unwrap();
        let root_id = catalog.add_root(&root).unwrap();
        catalog
            .scan(&root_id, &AtomicBool::new(false), |_| {})
            .unwrap();
        let file_id = catalog.query(Query::default()).unwrap().files[0].id.clone();

        assert!(resolve_drag_paths(&catalog, &[]).is_err());
        let too_many: Vec<String> = (0..101).map(|_| file_id.clone()).collect();
        assert!(resolve_drag_paths(&catalog, &too_many).is_err());
        assert!(resolve_drag_paths(&catalog, &["unknown-id".into()]).is_err());

        let resolved = resolve_drag_paths(&catalog, &[file_id.clone(), file_id.clone()]).unwrap();
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0], wav_path.canonicalize().unwrap());
    }
}
