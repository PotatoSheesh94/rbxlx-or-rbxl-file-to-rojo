use crate::structures::*;
use serde::{Serialize, Serializer, ser::SerializeMap};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::Write,
    path::{Component, Path, PathBuf},
};

const SRC: &str = "src";

/// Accept only normal relative path components from untrusted instance names.
/// This prevents a malformed Roblox hierarchy from writing outside the project.
fn is_safe_relative_path(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
}

fn safe_output_path(root: &Path, relative: &Path) -> PathBuf {
    assert!(
        is_safe_relative_path(relative),
        "Refusing to write outside the generated project: {:?}",
        relative
    );
    root.join(relative)
}

fn serialize_project_tree<S: Serializer>(
    tree: &BTreeMap<String, TreePartition>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    let mut map = serializer.serialize_map(Some(tree.len() + 1))?;
    map.serialize_entry("$className", "DataModel")?;
    for (k, v) in tree {
        map.serialize_entry(k, v)?;
    }
    map.end()
}

#[derive(Clone, Debug, Serialize)]
struct Project {
    name: String,
    #[serde(serialize_with = "serialize_project_tree")]
    tree: BTreeMap<String, TreePartition>,
}

impl Project {
    fn new() -> Self {
        Self {
            name: "project".to_string(),
            tree: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct FileSystem {
    project: Project,
    root: PathBuf,
    source: PathBuf,
}

impl FileSystem {
    pub fn from_root(root: PathBuf) -> Self {
        let source = root.join(SRC);
        let project = Project::new();

        fs::create_dir_all(&source).expect("could not create project source directory");

        Self {
            project,
            root,
            source,
        }
    }
}

impl InstructionReader for FileSystem {
    fn read_instruction<'a>(&mut self, instruction: Instruction<'a>) {
        match instruction {
            Instruction::AddToTree {
                name,
                mut partition,
            } => {
                assert!(
                    !self.project.tree.contains_key(&name),
                    "Duplicate item added to tree! Instances can't have the same name: {}",
                    name
                );

                if let Some(path) = partition.path {
                    let path = PathBuf::from(SRC).join(path);
                    assert!(
                        is_safe_relative_path(&path),
                        "Unsafe Rojo tree path: {:?}",
                        path
                    );
                    partition.path = Some(path);
                }

                for child in partition.children.values_mut() {
                    if let Some(path) = &child.path {
                        let path = PathBuf::from(SRC).join(path);
                        assert!(
                            is_safe_relative_path(&path),
                            "Unsafe Rojo child path: {:?}",
                            path
                        );
                        child.path = Some(path);
                    }
                }

                self.project.tree.insert(name, partition);
            }

            Instruction::CreateFile { filename, contents } => {
                let output_path = safe_output_path(&self.source, &filename);
                let mut file = File::create(&output_path).unwrap_or_else(|error| {
                    panic!("can't create file {:?}: {:?}", filename, error)
                });
                file.write_all(&contents).unwrap_or_else(|error| {
                    panic!("can't write to file {:?} due to {:?}", filename, error)
                });
            }

            Instruction::CreateFolder { folder } => {
                let output_path = safe_output_path(&self.source, &folder);
                fs::create_dir_all(&output_path).unwrap_or_else(|error| {
                    panic!("can't write to folder {:?}: {:?}", folder, error)
                });
            }
        }
    }

    fn finish_instructions(&mut self) {
        let mut file = File::create(self.root.join("default.project.json"))
            .expect("can't create default.project.json");
        file.write_all(
            serde_json::to_string_pretty(&self.project)
                .expect("couldn't serialize project")
                .as_bytes(),
        )
        .expect("can't write project");
    }
}

#[cfg(test)]
mod path_safety_tests {
    use super::*;

    #[test]
    fn accepts_normal_nested_paths() {
        assert!(is_safe_relative_path(Path::new(
            "Workspace/Folder/Script.lua"
        )));
    }

    #[test]
    fn rejects_parent_directory_traversal() {
        assert!(!is_safe_relative_path(Path::new("../outside.txt")));
        assert!(!is_safe_relative_path(Path::new(
            "Workspace/../../outside.txt"
        )));
    }

    #[test]
    fn rejects_absolute_and_empty_paths() {
        assert!(!is_safe_relative_path(Path::new("/outside.txt")));
        assert!(!is_safe_relative_path(Path::new("")));
    }
}
