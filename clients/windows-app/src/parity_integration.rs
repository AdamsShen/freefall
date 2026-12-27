//! App-owned entry points for the same workflows exposed by the Mac client.
use super::*;

pub(crate) fn python_runtime() -> Option<brain_service::PythonRuntime> {
    brain_service::resolve_python(&std::env::current_exe().ok()?, &std::env::current_dir().ok()?)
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

