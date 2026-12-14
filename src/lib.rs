use log::{debug, warn};
use rbx_dom_weak::{
    Instance, InstanceBuilder, Ustr, WeakDom,
    types::{Attributes, Ref, Variant},
};
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
};

use structures::*;

pub mod filesystem;
pub mod structures;

#[cfg(test)]
mod tests;

lazy_static::lazy_static! {
    static ref NON_TREE_SERVICES: HashSet<&'static str> = include_str!("./non-tree-services.txt").lines().collect();
    static ref RESPECTED_SERVICES: HashSet<&'static str> = include_str!("./respected-services.txt").lines().collect();
}

struct TreeIterator<'a, I: InstructionReader + ?Sized> {
    instruction_reader: &'a mut I,
    path: &'a Path,
    tree: &'a WeakDom,
}

fn repr_instance<'a>(
    base: &'a Path,
    child: &'a Instance,
    has_scripts: &'a HashMap<Ref, bool>,
) -> Option<(Vec<Instruction<'a>>, Cow<'a, Path>)> {
    if has_scripts.get(&child.referent()) != Some(&true) {
        return None;
    }

    match child.class.as_str() {
        "Folder" => {
            let folder_path = base.join(&child.name);
            let owned: Cow<'a, Path> = Cow::Owned(folder_path);
            let clone = owned.clone();
            Some((
                vec![
                    Instruction::CreateFolder { folder: clone },
                    Instruction::CreateFile {
                        filename: Cow::Owned(owned.join("init.meta.json")),
                        contents: Cow::Owned(
                            serde_json::to_string_pretty(&MetaFile {
                                class_name: None,
                                properties: properties_for_instance(child),
                                ignore_unknown_instances: true,
                            })
                            .unwrap()
                            .as_bytes()
                            .into(),
                        ),
                    },
                ],
                owned,
            ))
        }

        "Script" | "LocalScript" | "ModuleScript" => {
            let extension = match child.class.as_str() {
                "Script" => ".server",
                "LocalScript" => ".client",
                "ModuleScript" => "",
                _ => unreachable!(),
            };

            let source = match child
                .properties
                .get(&Ustr::from("Source"))
                .expect("no Source")
            {
                Variant::String(value) => value,
                _ => unreachable!(),
            }
            .as_bytes();

            if child.children().is_empty() {
                let mut instructions = vec![Instruction::CreateFile {
                    filename: Cow::Owned(base.join(format!("{}{}.lua", child.name, extension))),
                    contents: Cow::Borrowed(source),
                }];
                let properties = properties_for_instance(child);
                if !properties.is_empty() {
                    let meta = MetaFile {
                        class_name: None,
                        properties,
                        ignore_unknown_instances: true,
                    };
                    instructions.push(Instruction::CreateFile {
                        filename: Cow::Owned(base.join(format!("{}.meta.json", child.name))),
                        contents: Cow::Owned(
                            serde_json::to_string_pretty(&meta)
                                .expect("couldn't serialize script meta")
                                .into_bytes(),
                        ),
                    });
                }
                Some((instructions, Cow::Borrowed(base)))
            } else {
                let meta_contents = Cow::Owned(
                    serde_json::to_string_pretty(&MetaFile {
                        class_name: None,
                        properties: properties_for_instance(child),
                        ignore_unknown_instances: true,
                    })
                    .expect("couldn't serialize meta")
                    .as_bytes()
                    .into(),
                );

                let folder_path: Cow<'a, Path> = Cow::Owned(base.join(&child.name));

                Some((
                    vec![
                        Instruction::CreateFolder {
                            folder: folder_path.clone(),
                        },
                        Instruction::CreateFile {
                            filename: Cow::Owned(
                                folder_path.join(format!("init{}.lua", extension)),
                            ),
                            contents: Cow::Borrowed(source),
                        },
                        Instruction::CreateFile {
                            filename: Cow::Owned(folder_path.join("init.meta.json")),
                            contents: meta_contents,
                        },
                    ],
                    folder_path,
                ))
            }
        }

        other_class => {
            // When all else fails, we can make a meta folder if there's scripts in it
            match rbx_reflection_database::get_bundled()
                .classes
                .get(other_class)
            {
                Some(reflected) => {
                    let treat_as_service = RESPECTED_SERVICES.contains(other_class);
                    let is_service = reflected.tags.contains(&rbx_reflection::ClassTag::Service);
                    // Don't represent services not in respected-services.
                    if is_service && !treat_as_service {
                        return None;
                    }

                    if treat_as_service {
                        // Don't represent empty services.
                        if child.children().is_empty() {
                            return None;
                        }

                        let new_base: Cow<'a, Path> = Cow::Owned(base.join(&child.name));
                        let mut instructions = Vec::new();

                        if !NON_TREE_SERVICES.contains(other_class) {
                            instructions
                                .push(Instruction::add_to_tree(child, new_base.to_path_buf()));
                        }

                        instructions.push(Instruction::CreateFolder {
                            folder: new_base.clone(),
                        });

                        return Some((instructions, new_base));
                    }
                }

                None => {
                    debug!("class is not in reflection? {}", other_class);
                }
            }

            // If there are scripts, we'll need to make a .meta.json folder
            let folder_path: Cow<'a, Path> = Cow::Owned(base.join(&child.name));
            let meta = MetaFile {
                class_name: Some(child.class.to_string()),
                properties: properties_for_instance(child),
                ignore_unknown_instances: true,
            };

            Some((
                vec![
                    Instruction::CreateFolder {
                        folder: folder_path.clone(),
                    },
                    Instruction::CreateFile {
                        filename: Cow::Owned(folder_path.join("init.meta.json")),
                        contents: Cow::Owned(
                            serde_json::to_string_pretty(&meta)
                                .expect("couldn't serialize meta")
                                .as_bytes()
                                .into(),
                        ),
                    },
                ],
                folder_path,
            ))
        }
    }
}

fn is_empty_service(instance: &Instance) -> bool {
    instance.children().is_empty()
        && rbx_reflection_database::get_bundled()
            .classes
            .get(instance.class.as_str())
            .is_some_and(|reflected| reflected.tags.contains(&rbx_reflection::ClassTag::Service))
}

fn is_service(instance: &Instance) -> bool {
    rbx_reflection_database::get_bundled()
        .classes
        .get(instance.class.as_str())
        .is_some_and(|reflected| reflected.tags.contains(&rbx_reflection::ClassTag::Service))
}

/// Serialize an instance subtree as a standalone Roblox model file. Prefer
/// binary output because it preserves more Roblox data types than XML.
fn serialize_instance_model(tree: &WeakDom, instance_ref: Ref) -> Option<(&'static str, Vec<u8>)> {
    let roots = [instance_ref];
    let mut binary = Vec::new();
    match rbx_binary::to_writer(&mut binary, tree, &roots) {
        Ok(()) => Some(("rbxm", binary)),
        Err(binary_error) => {
            let mut xml = Vec::new();
            match rbx_xml::to_writer_default(&mut xml, tree, &roots) {
                Ok(()) => Some(("rbxmx", xml)),
                Err(xml_error) => {
                    warn!(
                        "Could not serialize instance subtree as binary ({binary_error}) or XML ({xml_error})"
                    );
                    None
                }
            }
        }
    }
}

/// Serialize duplicate-named siblings inside a single Folder model. Rojo's
/// project tree uses child names as unique keys, while Roblox permits duplicate
/// sibling names. This wrapper keeps the original instances and their names
/// intact instead of dropping or renaming them.
fn serialize_duplicate_group_model(
    tree: &WeakDom,
    instance_refs: &[Ref],
    wrapper_name: &str,
) -> Option<(&'static str, Vec<u8>)> {
    let mut wrapper = InstanceBuilder::new("Folder").with_name(wrapper_name.to_owned());
    for instance_ref in instance_refs {
        wrapper = wrapper.with_child(clone_instance_builder(tree, *instance_ref));
    }

    let wrapped_tree = WeakDom::new(InstanceBuilder::new("DataModel").with_child(wrapper));
    let wrapper_ref = wrapped_tree.root().children()[0];
    serialize_instance_model(&wrapped_tree, wrapper_ref)
}

fn safe_model_filename(index: usize, instance_name: &str, extension: &str) -> String {
    let safe_name: String = instance_name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                character
            } else {
                '_'
            }
        })
        .collect();
    let safe_name = if safe_name.is_empty() {
        "Instance"
    } else {
        &safe_name
    };
    format!("{index:04}_{safe_name}.{extension}")
}

impl<'a, I: InstructionReader + ?Sized> TreeIterator<'a, I> {
    fn visit_instructions(&mut self, instance: &Instance, has_scripts: &HashMap<Ref, bool>) {
        let mut duplicate_groups = HashMap::<String, Vec<(usize, Ref)>>::new();
        for (index, child_id) in instance.children().iter().enumerate() {
            let child = self.tree.get_by_ref(*child_id).expect("got fake child id?");
            duplicate_groups
                .entry(child.name.clone())
                .or_default()
                .push((index, *child_id));
        }

        let existing_names: HashSet<String> = duplicate_groups.keys().cloned().collect();
        let mut handled_duplicate_names = HashSet::new();
        let mut used_duplicate_mount_names = HashSet::new();

        for (child_index, child_id) in instance.children().iter().enumerate() {
            let child = self.tree.get_by_ref(*child_id).expect("got fake child id?");

            if let Some(group) = duplicate_groups
                .get(&child.name)
                .filter(|group| group.len() > 1)
            {
                if !handled_duplicate_names.insert(child.name.clone()) {
                    continue;
                }

                let base_name = format!("{}__DuplicateInstances", child.name);
                let mut candidate = base_name.clone();
                let mut suffix = 1;
                let mount_name = loop {
                    let filename = safe_model_filename(group[0].0, &candidate, "rbxm");
                    let file_stem = Path::new(&filename)
                        .file_stem()
                        .and_then(|stem| stem.to_str())
                        .expect("safe model filename must have a valid file stem")
                        .to_owned();
                    if !existing_names.contains(&file_stem)
                        && !used_duplicate_mount_names.contains(&file_stem)
                    {
                        break file_stem;
                    }
                    candidate = format!("{base_name}_{suffix}");
                    suffix += 1;
                };
                used_duplicate_mount_names.insert(mount_name.clone());

                let instance_refs: Vec<Ref> = group.iter().map(|(_, referent)| *referent).collect();
                let Some((extension, contents)) =
                    serialize_duplicate_group_model(self.tree, &instance_refs, &mount_name)
                else {
                    continue;
                };
                let filename = format!("{mount_name}.{extension}");

                warn!(
                    "Grouped {} sibling instances named '{}' into '{}' because Rojo project trees require unique child names. Original instance names are preserved inside the grouped model.",
                    group.len(),
                    child.name,
                    mount_name
                );

                if self.path.as_os_str().is_empty() {
                    self.instruction_reader
                        .read_instruction(Instruction::AddToTree {
                            name: mount_name.clone(),
                            partition: Instruction::model_partition(PathBuf::from(
                                filename.as_str(),
                            )),
                        });
                }
                self.instruction_reader
                    .read_instruction(Instruction::CreateFile {
                        filename: Cow::Owned(self.path.join(filename)),
                        contents: Cow::Owned(contents),
                    });
                continue;
            }

            let (mut instructions_to_create_base, path) = if child.class == "StarterPlayer"
                && has_scripts.get(child_id) == Some(&true)
            {
                // We can't respect StarterPlayer as a service, because then Rojo
                // tries to delete StarterPlayerScripts and whatnot, which is not valid.
                let folder_path: Cow<'a, Path> = Cow::Owned(self.path.join(&child.name));
                let mut instructions = vec![Instruction::CreateFolder {
                    folder: folder_path.clone(),
                }];
                let mut child_partitions = BTreeMap::new();
                let mut handled_duplicate_names = HashSet::new();
                let mut duplicate_groups = HashMap::<String, Vec<(usize, Ref)>>::new();
                for (index, child_ref) in child.children().iter().enumerate() {
                    let child_instance = self.tree.get_by_ref(*child_ref).unwrap();
                    duplicate_groups
                        .entry(child_instance.name.clone())
                        .or_default()
                        .push((index, *child_ref));
                }

                for (index, child_ref) in child.children().iter().enumerate() {
                    let child_instance = self.tree.get_by_ref(*child_ref).unwrap();
                    if let Some(group) = duplicate_groups
                        .get(&child_instance.name)
                        .filter(|group| group.len() > 1)
                    {
                        if !handled_duplicate_names.insert(child_instance.name.clone()) {
                            continue;
                        }

                        let base_name = format!("{}__DuplicateInstances", child_instance.name);
                        let existing_names: HashSet<String> =
                            duplicate_groups.keys().cloned().collect();
                        let mut candidate = base_name.clone();
                        let mut suffix = 1;
                        let mount_name = loop {
                            let filename = safe_model_filename(group[0].0, &candidate, "rbxm");
                            let file_stem = Path::new(&filename)
                                .file_stem()
                                .and_then(|stem| stem.to_str())
                                .expect("safe model filename must have a valid file stem")
                                .to_owned();
                            if !existing_names.contains(&file_stem)
                                && !child_partitions.contains_key(&file_stem)
                            {
                                break file_stem;
                            }
                            candidate = format!("{base_name}_{suffix}");
                            suffix += 1;
                        };

                        let instance_refs: Vec<Ref> =
                            group.iter().map(|(_, referent)| *referent).collect();
                        let Some((extension, _contents)) = serialize_duplicate_group_model(
                            self.tree,
                            &instance_refs,
                            &mount_name,
                        ) else {
                            continue;
                        };
                        let filename = safe_model_filename(group[0].0, &mount_name, extension);
                        child_partitions.insert(
                            mount_name.clone(),
                            Instruction::model_partition(folder_path.join(filename)),
                        );
                        warn!(
                            "Grouped {} StarterPlayer sibling instances named '{}' into '{}' because Rojo project trees require unique child names. Original instance names are preserved inside the grouped model.",
                            group.len(),
                            child_instance.name,
                            mount_name
                        );
                        continue;
                    }

                    let partition = if has_scripts.get(child_ref) == Some(&true) {
                        Instruction::partition(
                            child_instance,
                            folder_path.join(&child_instance.name),
                        )
                    } else {
                        if is_empty_service(child_instance) {
                            continue;
                        }
                        let Some((extension, contents)) =
                            serialize_instance_model(self.tree, *child_ref)
                        else {
                            continue;
                        };
                        let filename = safe_model_filename(index, &child_instance.name, extension);
                        instructions.push(Instruction::CreateFile {
                            filename: Cow::Owned(folder_path.join(&filename)),
                            contents: Cow::Owned(contents),
                        });
                        Instruction::model_partition(folder_path.join(filename))
                    };
                    child_partitions.insert(child_instance.name.clone(), partition);
                }

                instructions.push(Instruction::AddToTree {
                    name: child.name.clone(),
                    partition: TreePartition {
                        class_name: Some(child.class.to_string()),
                        children: child_partitions,
                        ignore_unknown_instances: true,
                        path: None,
                        properties: properties_for_instance(child),
                    },
                });
                (instructions, folder_path)
            } else {
                match repr_instance(self.path, child, has_scripts) {
                    Some((instructions_to_create_base, path)) => {
                        (instructions_to_create_base, path)
                    }
                    None => {
                        if is_empty_service(child) {
                            continue;
                        }
                        let Some((extension, contents)) =
                            serialize_instance_model(self.tree, *child_id)
                        else {
                            continue;
                        };
                        let filename = safe_model_filename(child_index, &child.name, extension);
                        if self.path.as_os_str().is_empty() {
                            self.instruction_reader
                                .read_instruction(Instruction::AddToTree {
                                    name: child.name.clone(),
                                    partition: Instruction::model_partition(PathBuf::from(
                                        filename.as_str(),
                                    )),
                                });
                        }
                        self.instruction_reader
                            .read_instruction(Instruction::CreateFile {
                                filename: Cow::Owned(self.path.join(filename)),
                                contents: Cow::Owned(contents),
                            });
                        continue;
                    }
                }
            };

            // Top-level folders and script-bearing containers need explicit
            // project-tree entries so Rojo can mount their generated directories.
            // Services already add their own entries unless they are intentionally
            // excluded from the tree.
            let already_in_tree = instructions_to_create_base
                .iter()
                .any(|instruction| matches!(instruction, Instruction::AddToTree { .. }));
            if self.path.as_os_str().is_empty()
                && !path.as_os_str().is_empty()
                && !already_in_tree
                && !is_service(child)
            {
                instructions_to_create_base.insert(
                    0,
                    Instruction::AddToTree {
                        name: child.name.clone(),
                        partition: Instruction::partition(child, path.to_path_buf()),
                    },
                );
            }

            self.instruction_reader
                .read_instructions(instructions_to_create_base);

            TreeIterator {
                instruction_reader: self.instruction_reader,
                path: &path,
                tree: self.tree,
            }
            .visit_instructions(child, has_scripts);
        }
    }
}

fn check_has_scripts(
    tree: &WeakDom,
    instance: &Instance,
    has_scripts: &mut HashMap<Ref, bool>,
) -> bool {
    let mut children_have_scripts = false;

    for child_id in instance.children() {
        let result = check_has_scripts(
            tree,
            tree.get_by_ref(*child_id).expect("fake child id?"),
            has_scripts,
        );

        children_have_scripts = children_have_scripts || result;
    }

    let result = match instance.class.as_str() {
        "Script" | "LocalScript" | "ModuleScript" => true,
        _ => children_have_scripts,
    };

    has_scripts.insert(instance.referent(), result);
    result
}

fn clone_instance_builder(tree: &WeakDom, instance_ref: Ref) -> InstanceBuilder {
    let instance = tree
        .get_by_ref(instance_ref)
        .expect("source instance referent was missing");
    let mut builder = InstanceBuilder::new(instance.class.to_string())
        .with_name(instance.name.clone())
        .with_referent(instance.referent())
        .with_properties(
            instance
                .properties
                .iter()
                .map(|(name, value)| (name.to_string(), value.clone())),
        );

    for child_ref in instance.children() {
        builder = builder.with_child(clone_instance_builder(tree, *child_ref));
    }

    builder
}

fn collect_instance_ids(
    tree: &WeakDom,
    instance_ref: Ref,
    path: String,
    ids: &mut HashMap<Ref, String>,
) {
    let instance = tree
        .get_by_ref(instance_ref)
        .expect("instance referent was missing while generating IDs");

    if !path.is_empty() {
        ids.insert(instance_ref, format!("rbxlx-to-rojo-{path}"));
    }

    for (index, child_ref) in instance.children().iter().enumerate() {
        let child = tree
            .get_by_ref(*child_ref)
            .expect("child instance referent was missing while generating IDs");
        let segment = format!("{}:{}[{index}]", child.class, child.name);
        let child_path = if path.is_empty() {
            segment
        } else {
            format!("{path}/{segment}")
        };
        collect_instance_ids(tree, *child_ref, child_path, ids);
    }
}

/// Translate Ref properties into Rojo's documented cross-file reference attributes.
/// Rojo 7.5+ resolves a source's Rojo_Target_<Property> attribute against the
/// target instance's Rojo_Id attribute.
fn prepare_rojo_references(tree: &mut WeakDom) {
    let root_ref = tree.root_ref();
    let mut instance_ids = HashMap::new();
    collect_instance_ids(tree, root_ref, String::new(), &mut instance_ids);

    let mut references = Vec::new();
    for source_ref in instance_ids.keys() {
        let source = tree
            .get_by_ref(*source_ref)
            .expect("source instance referent was missing");
        for (property_name, value) in &source.properties {
            if let Variant::Ref(target_ref) = value {
                let target = if !target_ref.is_none()
                    && *target_ref != root_ref
                    && tree
                        .get_by_ref(*target_ref)
                        .is_some_and(|target| !is_empty_service(target))
                {
                    Some(*target_ref)
                } else {
                    None
                };
                references.push((*source_ref, property_name.to_string(), target));
            }
        }
    }

    let target_ids: HashMap<Ref, String> = references
        .iter()
        .filter_map(|(_, _, target_ref)| {
            target_ref.map(|target_ref| {
                (
                    target_ref,
                    instance_ids
                        .get(&target_ref)
                        .expect("reference target did not receive a stable ID")
                        .clone(),
                )
            })
        })
        .collect();

    for (target_ref, target_id) in &target_ids {
        let target = tree
            .get_by_ref_mut(*target_ref)
            .expect("reference target disappeared during preparation");
        let mut attributes = match target.properties.get(&Ustr::from("Attributes")) {
            Some(Variant::Attributes(attributes)) => attributes.clone(),
            _ => Attributes::new(),
        };
        attributes.insert("Rojo_Id".to_owned(), Variant::String(target_id.clone()));
        target
            .properties
            .insert(Ustr::from("Attributes"), Variant::Attributes(attributes));
    }

    for (source_ref, property_name, target_ref) in references {
        let source = tree
            .get_by_ref_mut(source_ref)
            .expect("reference source disappeared during preparation");
        if let Some(target_ref) = target_ref {
            let target_id = target_ids
                .get(&target_ref)
                .expect("reference target did not receive a Rojo ID")
                .clone();
            let mut attributes = match source.properties.get(&Ustr::from("Attributes")) {
                Some(Variant::Attributes(attributes)) => attributes.clone(),
                _ => Attributes::new(),
            };
            attributes.insert(
                format!("Rojo_Target_{property_name}"),
                Variant::String(target_id),
            );
            source
                .properties
                .insert(Ustr::from("Attributes"), Variant::Attributes(attributes));
        }
        source
            .properties
            .remove(&Ustr::from(property_name.as_str()));
    }
}

fn has_reference_properties(tree: &WeakDom, instance_ref: Ref) -> bool {
    let instance = tree
        .get_by_ref(instance_ref)
        .expect("instance referent was missing while checking references");
    instance
        .properties
        .values()
        .any(|value| matches!(value, Variant::Ref(_)))
        || instance
            .children()
            .iter()
            .any(|child_ref| has_reference_properties(tree, *child_ref))
}

fn process_tree(tree: &WeakDom, instruction_reader: &mut dyn InstructionReader) {
    let root = tree.root_ref();
    let root_instance = tree.get_by_ref(root).expect("fake root id?");
    let path = PathBuf::new();

    let mut has_scripts = HashMap::new();
    check_has_scripts(tree, root_instance, &mut has_scripts);

    TreeIterator {
        instruction_reader,
        path: &path,
        tree,
    }
    .visit_instructions(root_instance, &has_scripts);

    instruction_reader.finish_instructions();
}

pub fn process_instructions(tree: &WeakDom, instruction_reader: &mut dyn InstructionReader) {
    if !has_reference_properties(tree, tree.root_ref()) {
        // Avoid duplicating the DOM for the common case where no Ref properties
        // need remapping.
        process_tree(tree, instruction_reader);
        return;
    }

    // Rebuild the tree with its original referents so generated reference IDs
    // remain stable across equivalent XML and binary conversions.
    let mut working_tree = WeakDom::new(clone_instance_builder(tree, tree.root_ref()));
    prepare_rojo_references(&mut working_tree);
    process_tree(&working_tree, instruction_reader);
}
