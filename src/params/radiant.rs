//! The 32 Radiant equivalent mixer modules, reusing compatible parameter tables until their individual
//! Radiant DSP implementations are ported. Names and identities are stable in saved projects.

use std::sync::LazyLock;

use super::{ModuleSpec, Role, base_module_spec};

pub(crate) static MODULES: LazyLock<Vec<ModuleSpec>> = LazyLock::new(|| {
    honeydew_audio::radiant::EFFECTS
        .iter()
        .map(|effect| {
            let mut module = *base_module_spec(effect.base_type_id).unwrap_or_else(|| {
                panic!(
                    "Radiant base module {} is not registered",
                    effect.base_type_id
                )
            });
            module.id = effect.id;
            module.display_name = effect.name;
            module.unique_name = effect.name;
            module.role = Role::Effect;
            module.legacy = false;
            module
        })
        .collect()
});
