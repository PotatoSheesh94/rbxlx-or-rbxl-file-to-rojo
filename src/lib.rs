use log::{debug, warn};
use rbx_dom_weak::{
    Instance, Ustr, WeakDom,
    types::{Ref, Variant},
};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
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

                let script_children_count = child
                    .children()
                    .iter()
                    .filter(|id| has_scripts.get(id) == Some(&true))
                    .count();

                let total_children_count = child.children().len();
                let folder_path: Cow<'a, Path> = Cow::Owned(base.join(&child.name));

                // If there's no script children, make a named meta file
                // If there's some script children, make a folder with a meta file
                // If there's only script children, don't bother with a meta file at all
                // TODO: Lot of redundant code here
                match script_children_count {
                    _ if script_children_count == total_children_count => {
                        let mut instructions = vec![
                            Instruction::CreateFolder {
                                folder: folder_path.clone(),
                            },
                            Instruction::CreateFile {
                                filename: Cow::Owned(
                                    folder_path.join(format!("init{}.lua", extension)),
                                ),
                                contents: Cow::Borrowed(source),
                            },
                        ];
                        if !properties_for_instance(child).is_empty() {
                            instructions.push(Instruction::CreateFile {
                                filename: Cow::Owned(folder_path.join("init.meta.json")),
                                contents: meta_contents,
                            });
                        }
                        Some((instructions, folder_path))
                    }

                    0 => Some((
                        vec![
                            Instruction::CreateFile {
                                filename: Cow::Owned(
                                    base.join(format!("{}{}.lua", child.name, extension)),
                                ),
                                contents: Cow::Borrowed(source),
                            },
                            Instruction::CreateFile {
                                filename: Cow::Owned(
                                    base.join(format!("{}.meta.json", child.name)),
                                ),
                                contents: meta_contents,
                            },
                        ],
                        Cow::Borrowed(base),
                    )),

                    _ => Some((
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
                    )),
                }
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
            .is_some_and(|reflected| {
                reflected
                    .tags
                    .contains(&rbx_reflection::ClassTag::Service)
            })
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
        for (child_index, child_id) in instance.children().iter().enumerate() {
            let child = self.tree.get_by_ref(*child_id).expect("got fake child id?");

            let (mut instructions_to_create_base, path) =
                if child.class == "StarterPlayer" && has_scripts.get(child_id) == Some(&true) {
                    // We can't respect StarterPlayer as a service, because then Rojo
                    // tries to delete StarterPlayerScripts and whatnot, which is not valid.
                    let folder_path: Cow<'a, Path> = Cow::Owned(self.path.join(&child.name));
                    let mut instructions = Vec::new();

                    if has_scripts.get(child_id) == Some(&true) {
                        instructions.push(Instruction::CreateFolder {
                            folder: folder_path.clone(),
                        });

                        instructions.push(Instruction::AddToTree {
                            name: child.name.clone(),
                            partition: TreePartition {
                                class_name: Some(child.class.to_string()),
                                children: child
                                    .children()
                                    .iter()
                                    .enumerate()
                                    .filter_map(|(index, child_id)| {
                                        let child = self.tree.get_by_ref(*child_id).unwrap();
                                        let partition = if has_scripts.get(child_id) == Some(&true) {
                                            Instruction::partition(
                                                child,
                                                folder_path.join(&child.name),
                                            )
                                        } else {
                                            let (extension, _) =
                                                serialize_instance_model(self.tree, *child_id)?;
                                            let filename =
                                                safe_model_filename(index, &child.name, extension);
                                            Instruction::model_partition(folder_path.join(filename))
                                        };
                                        Some((child.name.clone(), partition))
                                    })
                                    .collect(),
                                ignore_unknown_instances: true,
                                path: None,
                                properties: properties_for_instance(child),
                            },
                        })
                    }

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
                                        partition: Instruction::model_partition(PathBuf::from(filename.as_str())),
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

            // A model file can have a Folder directly under its DataModel root,
            // rather than under a Roblox service. Such folders still need an
            // explicit Rojo tree entry or their exported scripts are orphaned.
            if self.path.as_os_str().is_empty() && child.class == "Folder" {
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

            // A script with only non-script children is represented as a
            // standalone script file. Do not export its non-script children
            // beside it, where Rojo would incorrectly mount them as siblings.
            let script_has_only_non_script_children = matches!(
                child.class.as_str(),
                "Script" | "LocalScript" | "ModuleScript"
            ) && !child.children().is_empty()
                && child
                    .children()
                    .iter()
                    .all(|id| has_scripts.get(id) != Some(&true));
            if script_has_only_non_script_children {
                continue;
            }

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

pub fn process_instructions(tree: &WeakDom, instruction_reader: &mut dyn InstructionReader) {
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
