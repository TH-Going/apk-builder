use crate::core::plugin_assembler;
use crate::error::{AppError, AppResult};
use crate::models::recipe::{AarInspectionResult, ModuleRecipe};
use crate::state::AppState;
use crate::utils::paths::{ensure_dir, read_json_file, write_json_file};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn builtin_recipes_dirs(state: &AppState) -> Vec<PathBuf> {
    let mut dirs = vec![
        state.resource_dir.join("resources").join("recipes"),
        state.resource_dir.join("recipes"),
    ];
    // 开发态 fallback：直接读取 src-tauri/resources/recipes
    let dev_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("resources")
        .join("recipes");
    dirs.push(dev_path);
    dirs
}

/// 加载全部内置配方与用户自定义配方（用户目录同名配方可覆盖内置）
pub fn list_recipes(state: &AppState) -> AppResult<Vec<ModuleRecipe>> {
    let mut map: BTreeMap<String, ModuleRecipe> = BTreeMap::new();

    for dir in builtin_recipes_dirs(state) {
        if dir.exists() {
            load_dir_into(&dir, &mut map);
            if !map.is_empty() {
                break;
            }
        }
    }

    let user_dir = state.get_settings().recipes_dir();
    if user_dir.exists() {
        load_dir_into(&user_dir, &mut map);
    }

    Ok(map.into_values().collect())
}

fn load_dir_into(dir: &Path, map: &mut BTreeMap<String, ModuleRecipe>) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension()
                .map(|e| e.eq_ignore_ascii_case("json"))
                .unwrap_or(false)
            {
                if let Ok(recipe) = read_json_file::<ModuleRecipe>(&p) {
                    map.insert(recipe.id.clone(), recipe);
                }
            }
        }
    }
}

pub fn upsert_recipe(state: &AppState, recipe: ModuleRecipe) -> AppResult<ModuleRecipe> {
    if recipe.id.trim().is_empty() || recipe.name.trim().is_empty() {
        return Err(AppError::invalid_input("配方 id 与 name 不能为空", None));
    }
    let user_dir = state.get_settings().recipes_dir();
    ensure_dir(&user_dir)?;
    let target = user_dir.join(format!("{}.json", recipe.id.trim()));
    write_json_file(&target, &recipe)?;
    state.emit_state_synced("recipes", Some(recipe.id.clone()));
    Ok(recipe)
}

pub fn delete_recipe(state: &AppState, recipe_id: &str) -> AppResult<()> {
    let target = state
        .get_settings()
        .recipes_dir()
        .join(format!("{recipe_id}.json"));
    if target.exists() {
        std::fs::remove_file(target)?;
    }
    state.emit_state_synced("recipes", Some(recipe_id.to_string()));
    Ok(())
}

pub fn inspect_aar(aar_path: &str) -> AppResult<AarInspectionResult> {
    plugin_assembler::inspect_aar(Path::new(aar_path))
}
