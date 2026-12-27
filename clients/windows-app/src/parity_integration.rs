//! App-owned entry points for the same workflows exposed by the Mac client.
use super::*;

pub(crate) fn python_runtime() -> Option<brain_service::PythonRuntime> {
    brain_service::resolve_python(&std::env::current_exe().ok()?, &std::env::current_dir().ok()?)
}

pub(crate) fn find_codex() -> Option<PathBuf> {
    chatgpt_plan::find_codex(
        std::env::var("FREEFALL_CODEX_BIN").ok().as_deref(),
        &PathBuf::from(std::env::var_os("USERPROFILE")?),
        &std::env::var("PATH").unwrap_or_default(),
        &std::env::current_dir().ok()?,
    )
}

#[tauri::command]
pub(crate) fn pointer_tolerance_get(state: State<'_, AppState>) -> pointer_tolerance::PointerTolerance {
    state.pointer_tolerance.current()
}

#[tauri::command]
pub(crate) fn pointer_tolerance_set(state: State<'_, AppState>, value: String) -> Result<pointer_tolerance::PointerTolerance, String> {
    if !matches!(value.as_str(), "sensitive" | "standard" | "assistive") {
        return Err("unknown pointer tolerance".into());
    }
    let tolerance = state.pointer_tolerance.save(pointer_tolerance::PointerTolerance::parse(&value))?;
    state.session.set_pointer_tolerance(tolerance.as_str())?;
    Ok(tolerance)
}

#[tauri::command]
pub(crate) async fn chatgpt_status(app: AppHandle) -> Result<chatgpt_plan::ChatGptPlanStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let path = find_codex().ok_or("A trusted Codex CLI was not found. Install Codex, then check again.")?;
        let selected = state.model_settings.selected().is_some_and(|choice| choice.provider == ModelProvider::ChatGpt);
        let status = state.chatgpt_sign_in.status(&path).unwrap_or_else(|| chatgpt_plan::probe_status(&path, selected));
        Ok(status)
    }).await.map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn chatgpt_login(app: AppHandle) -> Result<chatgpt_plan::ChatGptPlanStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let path = find_codex().ok_or("A trusted Codex CLI was not found. Install Codex, then sign in.")?;
        let selected = state.model_settings.selected().is_some_and(|choice| choice.provider == ModelProvider::ChatGpt);
        state.chatgpt_sign_in.start(&path, selected)
    }).await.map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) fn chatgpt_cancel(state: State<'_, AppState>) {
    state.chatgpt_sign_in.cancel_all();
}

#[tauri::command]
pub(crate) async fn ollama_status(app: AppHandle) -> Result<ollama_lifecycle::LifecycleStatus, String> {
    tauri::async_runtime::spawn_blocking(move || app.state::<AppState>().ollama.status())
        .await.map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) async fn ollama_start(app: AppHandle) -> Result<ollama_lifecycle::LifecycleStatus, String> {
    tauri::async_runtime::spawn_blocking(move || app.state::<AppState>().ollama.start())
        .await.map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn ollama_pull(app: AppHandle, model: String) -> Result<ollama_lifecycle::LifecycleStatus, String> {
    tauri::async_runtime::spawn_blocking(move || app.state::<AppState>().ollama.pull_vision(&model))
        .await.map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn ollama_cancel(app: AppHandle) -> Result<ollama_lifecycle::LifecycleStatus, String> {
    tauri::async_runtime::spawn_blocking(move || app.state::<AppState>().ollama.cancel())
        .await.map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) async fn demo_first_task(app: AppHandle, mode: String, instant: Option<bool>) -> Result<AppSnapshot, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let task = if instant.unwrap_or(false) {
            demo_first_task::prepare_instant_first_task(&mode)?
        } else {
            demo_first_task::prepare_first_task(&mode, "scroll down", false, false)?
        };
        let before = state.controller.snapshot()?;
        if before.current_task.as_ref().is_some_and(|task| matches!(task.state.as_str(), "active" | "queued")) {
            return Err("Finish or stop the current task before starting the Demo.".into());
        }
        stop_live_if_running(&state)?;
        state.model_settings.select(&task.provider, &task.model)?;
        restart_brain_for_runtime_settings(&state)?;
        let disclosure = refresh_data_disclosure(&state, false)?;
        if !disclosure.consented || !disclosure.screen_shared {
            return Err("Confirm the offline Demo recipients on Home, then start the Demo again.".into());
        }
        connect_requested(&state, ConnectionSettings {
            url: DEFAULT_BRAIN_URL.into(), mode: task.mode.as_str().into(), private: None,
        }, None)?;
        state.session.submit(task.text)?;
        state.controller.snapshot()
    }).await.map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) fn update_status(state: State<'_, AppState>) -> update_manager::UpdateState {
    state.updates.state()
}

#[tauri::command]
pub(crate) fn update_daily(state: State<'_, AppState>, enabled: bool) -> Result<update_manager::UpdateState, String> {
    Ok(state.updates.set_daily_opt_in(enabled))
}

#[tauri::command]
pub(crate) async fn update_check(app: AppHandle) -> Result<update_manager::UpdateState, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let runtime = python_runtime().ok_or("The bundled update runtime is unavailable")?;
        app.state::<AppState>().updates.check(&runtime)
    }).await.map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn update_download(app: AppHandle) -> Result<update_manager::UpdateState, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let runtime = python_runtime().ok_or("The bundled update runtime is unavailable")?;
        app.state::<AppState>().updates.download(&runtime)
    }).await.map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn update_install(app: AppHandle) -> Result<update_manager::UpdateState, String> {
    tauri::async_runtime::spawn_blocking(move || app.state::<AppState>().updates.install())
        .await.map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn update_rollback(app: AppHandle) -> Result<update_manager::UpdateState, String> {
    tauri::async_runtime::spawn_blocking(move || app.state::<AppState>().updates.rollback())
        .await.map_err(|error| error.to_string())?
}

/// The opt-in daily update check, like the Mac client's `dailyTick`: it only
/// runs while the setting is on and at most once a day, and never while a
/// task is under way.
pub(crate) fn spawn_update_daily_check(app: AppHandle) {
    let _ = thread::Builder::new()
        .name("freefall-update-daily".into())
        .spawn(move || loop {
            thread::sleep(Duration::from_secs(60 * 60));
            let state = app.state::<AppState>();
            if !state.updates.should_daily_check(now_epoch()) {
                continue;
            }
            let snapshot = match state.controller.snapshot() {
                Ok(snapshot) => snapshot,
                Err(_) => continue,
            };
            if snapshot.current_task.is_some() {
                continue;
            }
            let runtime = match python_runtime() {
                Some(runtime) => runtime,
                None => continue,
            };
            let _ = state.updates.check(&runtime);
        });
}

fn now_epoch() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
