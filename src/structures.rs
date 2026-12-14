use log::warn;
use rbx_dom_weak::{Instance, types::Variant};
use serde::{Deserialize, Serialize, Serializer};
use std::{
    borrow::Cow,
    collections::BTreeMap,
    path::{Path, PathBuf},
};

// Windows issues!
fn replace_backslashes<S: Serializer>(
    path: &Option<PathBuf>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match path {
        Some(value) => value
            .to_string_lossy()
            .replace("\\", "/")
            .serialize(serializer),

        None => serializer.serialize_none(),
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct TreePartition {
    #[serde(rename = "$className")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class_name: Option<String>,

    #[serde(flatten)]
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub children: BTreeMap<String, TreePartition>,

    #[serde(rename = "$ignoreUnknownInstances")]
    pub ignore_unknown_instances: bool,

    #[serde(rename = "$path")]
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(serialize_with = "replace_backslashes")]
    pub path: Option<PathBuf>,
    #[serde(rename = "$properties")]
    #[serde(default)]
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub properties: BTreeMap<String, serde_json::Value>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct MetaFile {
    #[serde(rename = "className")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub class_name: Option<String>,

    #[serde(rename = "properties")]
    #[serde(default)]
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub properties: BTreeMap<String, serde_json::Value>,
    #[serde(rename = "ignoreUnknownInstances")]
    pub ignore_unknown_instances: bool,
}

#[derive(Clone, Debug)]
pub enum Instruction<'a> {
    AddToTree {
        name: String,
        partition: TreePartition,
    },

    CreateFile {
        filename: Cow<'a, Path>,
        contents: Cow<'a, [u8]>,
    },

    CreateFolder {
        folder: Cow<'a, Path>,
    },
}

impl<'a> Instruction<'a> {
    pub fn add_to_tree(instance: &Instance, path: PathBuf) -> Self {
        Instruction::AddToTree {
            name: instance.name.clone(),
            partition: Instruction::partition(instance, path),
        }
    }

    pub fn partition(instance: &Instance, path: PathBuf) -> TreePartition {
        // The mounted directory's init.meta.json or init script already
        // determines its class. Duplicating $className in the project tree
        // makes Rojo reject non-Folder instances such as Tools and Scripts.
        TreePartition {
            class_name: None,
            children: BTreeMap::new(),
            ignore_unknown_instances: true,
            path: Some(path),
            properties: properties_for_instance(instance),
        }
    }

    pub fn model_partition(path: PathBuf) -> TreePartition {
        TreePartition {
            class_name: None,
            children: BTreeMap::new(),
            ignore_unknown_instances: true,
            path: Some(path),
            properties: BTreeMap::new(),
        }
    }
}

/// Convert the serializable Roblox properties into Rojo's explicit property format.
/// Instance identity and script source are represented elsewhere in the project.
pub fn properties_for_instance(instance: &Instance) -> BTreeMap<String, serde_json::Value> {
    let mut properties = BTreeMap::new();

    for (name, value) in &instance.properties {
        let name = name.as_str();
        if matches!(name, "Name" | "Source" | "ScriptGuid" | "LinkedSource") {
            continue;
        }

        if let Variant::Tags(tags) = value
            && tags.is_empty()
        {
            continue;
        }

        // Rojo supports a defined subset of Roblox attribute value types.
        // Keep only those types so one newer/unsupported attribute cannot make
        // the entire generated project fail to build.
        if let Variant::Attributes(attributes) = value {
            let encoded_attributes: BTreeMap<String, serde_json::Value> = attributes
                .iter()
                .filter_map(|(attribute_name, attribute_value)| {
                    if !matches!(
                        attribute_value,
                        Variant::Bool(_)
                            | Variant::BrickColor(_)
                            | Variant::CFrame(_)
                            | Variant::Color3(_)
                            | Variant::ColorSequence(_)
                            | Variant::Float64(_)
                            | Variant::Enum(_)
                            | Variant::Font(_)
                            | Variant::NumberRange(_)
                            | Variant::NumberSequence(_)
                            | Variant::Rect(_)
                            | Variant::String(_)
                            | Variant::UDim(_)
                            | Variant::UDim2(_)
                            | Variant::Vector2(_)
                            | Variant::Vector3(_)
                    ) {
                        warn!(
                            "Omitting unsupported Roblox attribute `{}` on {} `{}` because Rojo's project format does not support its value type",
                            attribute_name, instance.class, instance.name
                        );
                        return None;
                    }

                    serde_json::to_value(attribute_value)
                        .ok()
                        .map(|encoded| (attribute_name.clone(), encoded))
                })
                .collect();

            properties.insert(
                name.to_owned(),
                serde_json::json!({"Attributes": encoded_attributes}),
            );
            continue;
        }

        // These values need instance-reference remapping or specialized Rojo
        // metadata and cannot safely be copied as ordinary explicit properties.
        if matches!(value, Variant::Ref(_)) {
            // References are remapped to Rojo_Id/Rojo_Target_* attributes before
            // the project tree is written. References to omitted instances are
            // intentionally removed without a warning.
            continue;
        }

        if matches!(
            value,
            Variant::SharedString(_) | Variant::NetAssetRef(_) | Variant::AssetContentMap(_)
        ) {
            warn!(
                "Omitting Roblox property `{}` on {} `{}` because this value requires metadata that Rojo's project format cannot represent",
                name, instance.class, instance.name
            );
            continue;
        }

        // Rojo's project format represents modern Content values as strings.
        // Only URI-backed content is portable. Empty and object-backed content
        // cannot be represented by this property format and must be omitted.
        if let Variant::Content(content) = value {
            if let Some(uri) = content.as_uri() {
                properties.insert(name.to_owned(), serde_json::json!(uri));
            } else {
                warn!(
                    "Omitting non-URI Roblox Content property `{}` on {} `{}` because it cannot be represented as a Rojo project string",
                    name, instance.class, instance.name
                );
            }
            continue;
        }

        // Do not emit every serde-serializable Variant blindly. rbx-dom adds
        // variants over time, but Rojo's project format only accepts a defined
        // set. Keep this allowlist aligned with Rojo's v7 property reference.
        if !matches!(
            value,
            Variant::Axes(_)
                | Variant::BinaryString(_)
                | Variant::Bool(_)
                | Variant::BrickColor(_)
                | Variant::CFrame(_)
                | Variant::Color3(_)
                | Variant::Color3uint8(_)
                | Variant::ColorSequence(_)
                | Variant::Enum(_)
                | Variant::Faces(_)
                | Variant::Float32(_)
                | Variant::Float64(_)
                | Variant::Font(_)
                | Variant::Int32(_)
                | Variant::Int64(_)
                | Variant::MaterialColors(_)
                | Variant::NumberRange(_)
                | Variant::NumberSequence(_)
                | Variant::PhysicalProperties(_)
                | Variant::Ray(_)
                | Variant::Rect(_)
                | Variant::String(_)
                | Variant::Tags(_)
                | Variant::UDim(_)
                | Variant::UDim2(_)
                | Variant::Vector2(_)
                | Variant::Vector2int16(_)
                | Variant::Vector3(_)
                | Variant::Vector3int16(_)
        ) {
            warn!(
                "Omitting unsupported Roblox property `{}` on {} `{}` because its value type is not supported by Rojo's v7 project format",
                name, instance.class, instance.name
            );
            continue;
        }

        if matches!(value, Variant::Bool(false)) && name == "Disabled" {
            continue;
        }

        let Ok(encoded) = serde_json::to_value(value) else {
            continue;
        };
        if !encoded.is_object() {
            continue;
        }

        // Rojo's current Variant format uses serde's externally tagged enum
        // representation, for example {"Bool": true} or {"Vector3": [1, 2, 3]}.
        properties.insert(name.to_owned(), encoded);
    }

    properties
}

pub trait InstructionReader {
    fn finish_instructions(&mut self) {}
    fn read_instruction<'a>(&mut self, instruction: Instruction<'a>);

    fn read_instructions<'a>(&mut self, instructions: Vec<Instruction<'a>>) {
        for instruction in instructions {
            self.read_instruction(instruction);
        }
    }
}
