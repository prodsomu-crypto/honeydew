//! The 32 Radiant mixer modules. On native targets their controls are read from the original
//! Radiant DSP metadata; unsupported targets retain the compatibility parameter layout.

use std::sync::LazyLock;

use super::{ModuleSpec, ParamSpec, Role, base_module_spec};

pub(crate) static MODULES: LazyLock<Vec<ModuleSpec>> = LazyLock::new(|| {
    honeydew_audio::radiant::EFFECTS
        .iter()
        .map(|effect| {
            if let Some(definitions) = honeydew_audio::radiant::parameter_definitions(effect.id) {
                let mut params = Vec::with_capacity(definitions.len() + 1);
                params.push(ParamSpec::ENABLE);
                for definition in definitions {
                    let name: &'static str = Box::leak(definition.name.into_boxed_str());
                    params.push(ParamSpec::plain(name, definition.default));
                }
                let params: &'static [ParamSpec] = Box::leak(params.into_boxed_slice());
                return ModuleSpec::effect(effect.id, effect.name, effect.name, false, params, &[]);
            }

            let mut module = *base_module_spec(effect.base_type_id).unwrap_or_else(|| {
                panic!(
                    "Radiant compatibility module {} is not registered",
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
