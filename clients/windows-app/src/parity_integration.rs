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

