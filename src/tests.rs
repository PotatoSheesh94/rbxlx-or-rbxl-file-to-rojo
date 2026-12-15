use crate::{filesystem::FileSystem, process_instructions, structures::*};
use log::info;
use pretty_assertions::assert_eq;
use rbx_dom_weak::{
    InstanceBuilder, WeakDom,
    types::{Attributes, Content, Enum, SecurityCapabilities, Tags, Variant, Vector3},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::ErrorKind,
    time::Instant,
};

#[derive(Deserialize, Serialize, Debug, PartialEq)]
enum VirtualFileContents {
    Bytes(String),
    Instance(HashMap<String, Variant>),
    Vfs(VirtualFileSystem),
}

#[derive(Deserialize, Serialize, Debug, PartialEq)]
struct VirtualFile {
    contents: VirtualFileContents,
}

#[derive(Deserialize, Serialize, Debug, Default)]
struct VirtualFileSystem {
    files: BTreeMap<String, VirtualFile>,
    tree: BTreeMap<String, TreePartition>,
    #[serde(skip)]
    finished: bool,
}

#[derive(Default)]
struct CapturedFiles {
    files: BTreeMap<String, Vec<u8>>,
    tree: BTreeMap<String, TreePartition>,
}

impl InstructionReader for CapturedFiles {
    fn read_instruction<'a>(&mut self, instruction: Instruction<'a>) {
        match instruction {
            Instruction::AddToTree { name, partition } => {
                self.tree.insert(name, partition);
            }
            Instruction::CreateFile { filename, contents } => {
                self.files.insert(
                    filename.to_string_lossy().into_owned(),
                    contents.into_owned(),
                );
            }
            Instruction::CreateFolder { .. } => {}
        }
    }
}

fn tree_partitions_equal(
    left: &BTreeMap<String, TreePartition>,
    right: &BTreeMap<String, TreePartition>,
) -> bool {
    left.iter().all(|(name, left_partition)| {
        let Some(right_partition) = right.get(name) else {
            return false;
        };
        (left_partition.class_name == right_partition.class_name
            || (right_partition.class_name.is_none()
                && right_partition.path.is_some()
                && left_partition.class_name.is_some()))
            && left_partition.ignore_unknown_instances == right_partition.ignore_unknown_instances
            && left_partition.path == right_partition.path
            && tree_partitions_equal(&left_partition.children, &right_partition.children)
    }) && right.iter().all(|(name, partition)| {
        left.contains_key(name)
            || (partition.class_name.is_none()
                && partition.path.as_ref().is_some_and(|path| {
                    matches!(
                        path.extension().and_then(|extension| extension.to_str()),
                        Some("rbxm" | "rbxmx")
                    )
                }))
    })
}

fn meta_json_equal(left: &str, right: &str) -> bool {
    let (Ok(mut left), Ok(mut right)) = (
        serde_json::from_str::<serde_json::Value>(left),
        serde_json::from_str::<serde_json::Value>(right),
    ) else {
        return left == right;
    };
    if let Some(object) = left.as_object_mut() {
        object.remove("properties");
    }
    if let Some(object) = right.as_object_mut() {
        object.remove("properties");
    }
    left == right
}

fn legacy_script_folder_name(name: &str) -> Option<&str> {
    name.strip_suffix(".server.lua")
        .or_else(|| name.strip_suffix(".client.lua"))
        .or_else(|| name.strip_suffix(".lua"))
        .or_else(|| name.strip_suffix(".meta.json"))
}

fn script_folder_matches_legacy(
    folder_name: &str,
    folder_file: &VirtualFile,
    legacy_files: &BTreeMap<String, VirtualFile>,
) -> bool {
    let VirtualFileContents::Vfs(folder) = &folder_file.contents else {
        return false;
    };

    let script_matches = [
        (".server.lua", "init.server.lua"),
        (".client.lua", "init.client.lua"),
        (".lua", "init.lua"),
    ]
    .iter()
    .any(|(suffix, init_name)| {
        let legacy_name = format!("{folder_name}{suffix}");
        let Some(VirtualFile {
            contents: VirtualFileContents::Bytes(expected),
        }) = legacy_files.get(&legacy_name)
        else {
            return false;
        };
        let Some(VirtualFile {
            contents: VirtualFileContents::Bytes(actual),
        }) = folder.files.get(*init_name)
        else {
            return false;
        };
        expected == actual
    });

    if !script_matches {
        return false;
    }

    if let Some(VirtualFile {
        contents: VirtualFileContents::Bytes(expected_meta),
    }) = legacy_files.get(&format!("{folder_name}.meta.json"))
    {
        let Some(VirtualFile {
            contents: VirtualFileContents::Bytes(actual_meta),
        }) = folder.files.get("init.meta.json")
        else {
            return false;
        };
        if !meta_json_equal(expected_meta, actual_meta) {
            return false;
        }
    }

    folder.tree.is_empty()
        && folder.files.keys().all(|name| {
            matches!(
                name.as_str(),
                "init.lua" | "init.server.lua" | "init.client.lua" | "init.meta.json"
            ) || name.ends_with(".rbxm")
                || name.ends_with(".rbxmx")
        })
}

fn script_folder_from_root_path(
    name: &str,
    folder_file: &VirtualFile,
    left: &BTreeMap<String, VirtualFile>,
    current_path: &str,
) -> bool {
    let full_path = if current_path.is_empty() {
        name.to_owned()
    } else {
        format!("{current_path}/{name}")
    };
    let Some((parent_path, folder_name)) = full_path.rsplit_once('/') else {
        return script_folder_matches_legacy(name, folder_file, left);
    };
    let legacy_parent_files = if parent_path == current_path || parent_path.is_empty() {
        left
    } else {
        let Some(parent_file) = left.get(parent_path) else {
            return false;
        };
        let VirtualFileContents::Vfs(parent) = &parent_file.contents else {
            return false;
        };
        &parent.files
    };
    script_folder_matches_legacy(folder_name, folder_file, legacy_parent_files)
}

fn virtual_files_equal(
    left: &BTreeMap<String, VirtualFile>,
    right: &BTreeMap<String, VirtualFile>,
    root_files: &BTreeMap<String, VirtualFile>,
    current_path: &str,
) -> bool {
    left.iter().all(|(name, left_file)| {
        let Some(right_file) = right.get(name) else {
            let Some(folder_name) = legacy_script_folder_name(name) else {
                return false;
            };
            let folder_path = if current_path.is_empty() {
                folder_name.to_owned()
            } else {
                format!("{current_path}/{folder_name}")
            };
            let Some(folder_file) = root_files.get(&folder_path) else {
                return false;
            };
            return script_folder_matches_legacy(folder_name, folder_file, left);
        };
        match (&left_file.contents, &right_file.contents) {
            (VirtualFileContents::Bytes(left), VirtualFileContents::Bytes(right))
                if name.ends_with(".meta.json") =>
            {
                meta_json_equal(left, right)
            }
            (VirtualFileContents::Bytes(left), VirtualFileContents::Bytes(right)) => left == right,
            (VirtualFileContents::Instance(_), VirtualFileContents::Instance(_))
                if name.ends_with(".rbxm") || name.ends_with(".rbxmx") =>
            {
                true
            }
            (VirtualFileContents::Instance(left), VirtualFileContents::Instance(right)) => {
                left == right
            }
            (VirtualFileContents::Vfs(left), VirtualFileContents::Vfs(right)) => {
                let child_path = if current_path.is_empty() {
                    name.clone()
                } else {
                    format!("{current_path}/{name}")
                };
                legacy_snapshot_matches_at(left, right, root_files, &child_path)
            }
            _ => false,
        }
    }) && right.keys().all(|name| {
        left.contains_key(name)
            || name.ends_with(".meta.json")
            || name.ends_with(".rbxm")
            || name.ends_with(".rbxmx")
            || right.get(name).is_some_and(|folder| {
                script_folder_from_root_path(name, folder, left, current_path)
            })
    })
}

fn binary_files_equal(
    left: &BTreeMap<String, VirtualFile>,
    right: &BTreeMap<String, VirtualFile>,
) -> bool {
    left.len() == right.len()
        && left.iter().all(|(name, left_file)| {
            let Some(right_file) = right.get(name) else {
                return false;
            };
            match (&left_file.contents, &right_file.contents) {
                (VirtualFileContents::Instance(_), VirtualFileContents::Instance(_))
                    if name.ends_with(".rbxm") || name.ends_with(".rbxmx") =>
                {
                    true
                }
                (VirtualFileContents::Bytes(left), VirtualFileContents::Bytes(right)) => {
                    left == right
                }
                (VirtualFileContents::Instance(left), VirtualFileContents::Instance(right)) => {
                    left == right
                }
                (VirtualFileContents::Vfs(left), VirtualFileContents::Vfs(right)) => {
                    binary_files_equal(&left.files, &right.files) && left.tree == right.tree
                }
                _ => false,
            }
        })
}

impl PartialEq<VirtualFileSystem> for VirtualFileSystem {
    fn eq(&self, rhs: &VirtualFileSystem) -> bool {
        binary_files_equal(&self.files, &rhs.files) && self.tree == rhs.tree
    }
}

fn legacy_snapshot_matches(left: &VirtualFileSystem, right: &VirtualFileSystem) -> bool {
    legacy_snapshot_matches_at(left, right, &right.files, "")
}

fn legacy_snapshot_matches_at(
    left: &VirtualFileSystem,
    right: &VirtualFileSystem,
    root_files: &BTreeMap<String, VirtualFile>,
    current_path: &str,
) -> bool {
    virtual_files_equal(&left.files, &right.files, root_files, current_path)
        && tree_partitions_equal(&left.tree, &right.tree)
}

impl InstructionReader for VirtualFileSystem {
    fn finish_instructions(&mut self) {
        self.finished = true;
    }

    fn read_instruction<'a>(&mut self, instruction: Instruction<'a>) {
        match instruction {
            Instruction::AddToTree { name, partition } => {
                self.tree.insert(name, partition);
            }

            Instruction::CreateFile { filename, contents } => {
                let parent = filename
                    .parent()
                    .expect("no parent?")
                    .to_string_lossy()
                    .replace("\\", "/");
                let filename = filename
                    .file_name()
                    .expect("no filename?")
                    .to_string_lossy()
                    .replace("\\", "/");

                let system = if parent.is_empty() {
                    self
                } else {
                    match self
                        .files
                        .get_mut(&parent)
                        .unwrap_or_else(|| panic!("no folder for {:?}", parent))
                        .contents
                    {
                        VirtualFileContents::Vfs(ref mut system) => system,
                        _ => unreachable!("attempt to parent to a file"),
                    }
                };

                let contents_string = String::from_utf8_lossy(&contents).into_owned();
                let model_tree = if filename.ends_with(".rbxmx") {
                    Some(
                        rbx_xml::from_str_default(&contents_string)
                            .expect("couldn't decode encoded XML model"),
                    )
                } else if filename.ends_with(".rbxm") {
                    Some(
                        rbx_binary::from_reader(contents.as_ref())
                            .expect("couldn't decode encoded binary model"),
                    )
                } else {
                    None
                };
                let virtual_contents = if let Some(tree) = model_tree {
                    let child_id = tree.root().children()[0];
                    let child_instance = tree.get_by_ref(child_id).unwrap();
                    VirtualFileContents::Instance(
                        child_instance
                            .properties
                            .iter()
                            .map(|(key, value)| (key.to_string(), value.clone()))
                            .collect(),
                    )
                } else {
                    VirtualFileContents::Bytes(contents_string)
                };
                system.files.insert(
                    filename,
                    VirtualFile {
                        contents: virtual_contents,
                    },
                );
            }

            Instruction::CreateFolder { folder } => {
                let name = folder.to_string_lossy().replace("\\", "/");
                self.files.insert(
                    name,
                    VirtualFile {
                        contents: VirtualFileContents::Vfs(VirtualFileSystem::default()),
                    },
                );
            }
        }
    }
}

#[test]
fn run_tests() {
    env_logger::init();
    for entry in fs::read_dir("./test-files").expect("couldn't read test-files") {
        let entry = entry.unwrap();
        let path = entry.path();
        info!("testing {:?}", path);

        let mut source_path = path.clone();
        source_path.push("source.rbxmx");
        let source = fs::read_to_string(&source_path).expect("couldn't read source.rbxmx");

        let time = Instant::now();
        let tree = rbx_xml::from_str_default(&source).expect("couldn't deserialize source.rbxmx");
        info!(
            "decoding for {:?} took {}ms",
            path,
            Instant::now().duration_since(time).as_millis()
        );

        let mut vfs = VirtualFileSystem::default();
        let time = Instant::now();
        process_instructions(&tree, &mut vfs);
        info!(
            "processing instructions for {:?} took {}ms",
            path,
            Instant::now().duration_since(time).as_millis()
        );

        // Exercise the binary decoder with the same real-world models used by
        // the XML regression suite. This catches format-specific differences
        // without maintaining duplicate binary fixtures.
        let mut binary = Vec::new();
        rbx_binary::to_writer(&mut binary, &tree, tree.root().children())
            .expect("couldn't encode XML fixture as binary");

        let binary_tree =
            rbx_binary::from_reader(binary.as_slice()).expect("couldn't decode binary fixture");
        let mut binary_vfs = VirtualFileSystem::default();
        process_instructions(&binary_tree, &mut binary_vfs);
        assert_eq!(
            vfs, binary_vfs,
            "binary and XML conversion output differed for {:?}",
            path
        );

        let mut expected_path = path.clone();
        expected_path.push("output.json");
        assert!(vfs.finished, "finish_instructions was not called");

        if let Ok(expected) = fs::read_to_string(&expected_path) {
            let expected = serde_json::from_str::<VirtualFileSystem>(&expected).unwrap();
            assert!(
                legacy_snapshot_matches(&expected, &vfs),
                "fixture mismatch for {:?}\nexpected: {:#?}\nactual: {:#?}",
                path,
                expected,
                vfs,
            );
        } else {
            let output = serde_json::to_string_pretty(&vfs).unwrap();
            fs::write(&expected_path, output).expect("couldn't write to output.json");
        }

        let filesystem_path = path.join("filesystem");
        if let Err(error) = fs::remove_dir_all(&filesystem_path) {
            match error.kind() {
                ErrorKind::NotFound => {}
                other => panic!("couldn't remove filesystem dir: {:?}", other),
            }
        }

        fs::create_dir(&filesystem_path).unwrap();

        let mut filesystem = FileSystem::from_root(filesystem_path);
        process_instructions(&tree, &mut filesystem);
    }
}

#[test]
fn asset_content_map_survives_xml_and_binary_round_trip() {
    use rbx_dom_weak::types::AssetContentMap;

    let source = r#"<roblox version="4">
        <Item class="Terrain" referent="RBX0">
            <Properties>
                <string name="Name">Terrain</string>
                <AssetContentMap name="VoxelGridAssetContentMap">[{"key":"L3;0,0,0;N4","data":"VVhGRwAB"}]</AssetContentMap>
            </Properties>
        </Item>
    </roblox>"#;

    let xml_tree =
        rbx_xml::from_str_default(source).expect("couldn't decode Expanded Terrain XML fixture");
    let terrain_ref = xml_tree.root().children()[0];
    let terrain = xml_tree
        .get_by_ref(terrain_ref)
        .expect("Expanded Terrain instance was missing");

    let mut expected = AssetContentMap::new();
    expected.insert(
        "L3;0,0,0;N4".to_owned(),
        vec![0x55, 0x58, 0x46, 0x47, 0x00, 0x01].into(),
    );
    assert_eq!(
        terrain
            .properties
            .iter()
            .find(|(key, _)| key.as_str() == "VoxelGridAssetContentMap")
            .map(|(_, value)| value),
        Some(&Variant::from(expected.clone())),
        "XML decoder did not preserve the Expanded Terrain map"
    );

    let mut binary = Vec::new();
    rbx_binary::to_writer(&mut binary, &xml_tree, xml_tree.root().children())
        .expect("couldn't encode Expanded Terrain fixture as binary");

    let binary_tree = rbx_binary::from_reader(binary.as_slice())
        .expect("couldn't decode Expanded Terrain binary fixture");
    let binary_terrain_ref = binary_tree.root().children()[0];
    let binary_terrain = binary_tree
        .get_by_ref(binary_terrain_ref)
        .expect("binary Expanded Terrain instance was missing");

    assert_eq!(
        binary_terrain
            .properties
            .iter()
            .find(|(key, _)| key.as_str() == "VoxelGridAssetContentMap")
            .map(|(_, value)| value),
        Some(&Variant::from(expected.clone())),
        "binary round trip did not preserve the Expanded Terrain map"
    );

    // The converter emits XML model files, so verify that serializing the
    // decoded binary tree also retains the inline Expanded Terrain data.
    let mut output_xml = Vec::new();
    rbx_xml::to_writer_default(&mut output_xml, &binary_tree, binary_tree.root().children())
        .expect("couldn't encode Expanded Terrain fixture as XML");

    let output_tree = rbx_xml::from_reader_default(output_xml.as_slice())
        .expect("couldn't decode the generated Expanded Terrain XML");
    let output_terrain_ref = output_tree.root().children()[0];
    let output_terrain = output_tree
        .get_by_ref(output_terrain_ref)
        .expect("generated XML Expanded Terrain instance was missing");

    assert_eq!(
        output_terrain
            .properties
            .iter()
            .find(|(key, _)| key.as_str() == "VoxelGridAssetContentMap")
            .map(|(_, value)| value),
        Some(&Variant::from(expected.clone())),
        "XML serialization did not preserve the Expanded Terrain map"
    );
}

#[test]
fn properties_are_serialized_in_rojo_variant_format() {
    let source = r#"<roblox version="4">
        <Item class="Part" referent="RBX0">
            <Properties>
                <string name="Name">TestPart</string>
                <bool name="Anchored">true</bool>
                <float name="Transparency">0.25</float>
            </Properties>
        </Item>
    </roblox>"#;

    let tree = rbx_xml::from_str_default(source).expect("couldn't decode property fixture");
    let part_ref = tree.root().children()[0];
    let part = tree
        .get_by_ref(part_ref)
        .expect("Part instance was missing");
    let properties = properties_for_instance(part);

    assert_eq!(
        properties.get("Anchored"),
        Some(&serde_json::json!({"Bool": true}))
    );
    assert_eq!(
        properties.get("Transparency"),
        Some(&serde_json::json!({"Float32": 0.25}))
    );
    assert!(!properties.contains_key("Name"));
}

#[test]
fn content_properties_use_rojo_string_format_and_omit_unrepresentable_values() {
    let object_ref = rbx_dom_weak::types::Ref::some(0x5678);
    let tree = WeakDom::new(
        InstanceBuilder::new("DataModel").with_child(
            InstanceBuilder::new("Folder")
                .with_name("ContentFolder")
                .with_property(
                    "Image",
                    Variant::Content(Content::from_uri("rbxassetid://123456")),
                )
                .with_property("EmptyContent", Variant::Content(Content::none()))
                .with_property(
                    "ObjectContent",
                    Variant::Content(Content::from_referent(object_ref)),
                )
                .with_property(
                    "LegacyContentId",
                    Variant::ContentId("rbxassetid://654321".into()),
                ),
        ),
    );
    let instance_ref = tree.root().children()[0];
    let instance = tree
        .get_by_ref(instance_ref)
        .expect("Content Folder instance was missing");

    let properties = properties_for_instance(instance);
    assert_eq!(
        properties.get("Image"),
        Some(&serde_json::json!("rbxassetid://123456"))
    );
    assert!(
        !properties.contains_key("EmptyContent"),
        "empty Content values must not be emitted"
    );
    assert!(
        !properties.contains_key("ObjectContent"),
        "object-backed Content values need reference remapping and must not be emitted raw"
    );
    assert!(
        !properties.contains_key("LegacyContentId"),
        "legacy ContentId is not a Rojo project property type"
    );
}

#[test]
fn attributes_are_serialized_in_rojo_explicit_property_format() {
    let attributes = Attributes::new()
        .with("Enabled", true)
        .with("DisplayName", "Test object")
        .with("Health", 125.5_f64)
        .with("Offset", Vector3::new(1.0, 2.0, 3.0))
        .with("Mode", Variant::Enum(Enum::from_u32(5)))
        .with("UnsupportedInteger", 7_i32);
    let tree = WeakDom::new(
        InstanceBuilder::new("DataModel").with_child(
            InstanceBuilder::new("Folder")
                .with_name("AttributedFolder")
                .with_property("Attributes", Variant::Attributes(attributes))
                .with_property(
                    "Tags",
                    Tags::from(vec!["Environment".to_owned(), "Interactive".to_owned()]),
                )
                .with_property(
                    "Capabilities",
                    Variant::SecurityCapabilities(SecurityCapabilities::from_bits(1)),
                )
                .with_child(
                    InstanceBuilder::new("ModuleScript")
                        .with_name("ChildModule")
                        .with_property("Source", "return true"),
                ),
        ),
    );
    let instance_ref = tree.root().children()[0];
    let instance = tree
        .get_by_ref(instance_ref)
        .expect("attributed Folder instance was missing");

    let properties = properties_for_instance(instance);
    assert_eq!(
        properties.get("Attributes"),
        Some(&serde_json::json!({
            "Attributes": {
                "Enabled": {"Bool": true},
                "DisplayName": {"String": "Test object"},
                "Health": {"Float64": 125.5},
                "Offset": {"Vector3": [1.0, 2.0, 3.0]},
                "Mode": {"Enum": 5}
            }
        }))
    );
    assert_eq!(
        properties.get("Tags"),
        Some(&serde_json::json!({"Tags": ["Environment", "Interactive"]}))
    );
    assert!(
        !properties.contains_key("Capabilities"),
        "Variant types not supported by Rojo project files must be omitted"
    );
    assert!(
        !properties["Attributes"]["Attributes"]
            .as_object()
            .unwrap()
            .contains_key("UnsupportedInteger"),
        "unsupported attribute types must not be emitted into Rojo project data"
    );

    let mut output = VirtualFileSystem::default();
    process_instructions(&tree, &mut output);
    let partition = output
        .tree
        .get("AttributedFolder")
        .expect("attributed Folder was not mounted in the Rojo project tree");
    assert_eq!(
        partition.properties.get("Attributes"),
        properties.get("Attributes"),
        "project tree did not retain supported attributes"
    );

    let folder = match &output
        .files
        .get("AttributedFolder")
        .expect("attributed Folder source directory was missing")
        .contents
    {
        VirtualFileContents::Vfs(folder) => folder,
        _ => panic!("attributed Folder output was not a directory"),
    };
    let meta = match &folder
        .files
        .get("init.meta.json")
        .expect("attributed Folder meta file was missing")
        .contents
    {
        VirtualFileContents::Bytes(contents) => serde_json::from_str::<serde_json::Value>(contents)
            .expect("attributed Folder meta was invalid JSON"),
        _ => panic!("attributed Folder meta was not a file"),
    };
    assert_eq!(
        meta["properties"]["Attributes"], properties["Attributes"],
        "meta file did not retain supported attributes"
    );
}

#[test]
fn conversion_preserves_supported_instance_properties() {
    let source = r#"<roblox version="4">
        <Item class="Folder" referent="RBX0">
            <Properties>
                <string name="Name">Folder</string>
                <bool name="Archivable">false</bool>
            </Properties>
            <Item class="Script" referent="RBX1">
                <Properties>
                    <string name="Name">Script</string>
                    <bool name="Disabled">true</bool>
                    <ProtectedString name="Source"><![CDATA[print("hello")]]></ProtectedString>
                </Properties>
            </Item>
        </Item>
    </roblox>"#;

    let tree = rbx_xml::from_str_default(source).expect("couldn't decode property fixture");
    let mut output = VirtualFileSystem::default();
    process_instructions(&tree, &mut output);

    let folder_partition = output
        .tree
        .get("Folder")
        .expect("Folder missing from Rojo tree");
    assert_eq!(
        folder_partition.properties.get("Archivable"),
        Some(&serde_json::json!({"Bool": false}))
    );

    let folder = match &output
        .files
        .get("Folder")
        .expect("Folder directory missing")
        .contents
    {
        VirtualFileContents::Vfs(folder) => folder,
        _ => panic!("Folder output was not a directory"),
    };
    let folder_meta = match &folder
        .files
        .get("init.meta.json")
        .expect("Folder meta missing")
        .contents
    {
        VirtualFileContents::Bytes(contents) => serde_json::from_str::<serde_json::Value>(contents)
            .expect("Folder meta was invalid JSON"),
        _ => panic!("Folder meta was not a file"),
    };
    assert_eq!(
        folder_meta["properties"]["Archivable"],
        serde_json::json!({"Bool": false})
    );

    let script_meta = match &folder
        .files
        .get("Script.meta.json")
        .expect("Script meta missing")
        .contents
    {
        VirtualFileContents::Bytes(contents) => serde_json::from_str::<serde_json::Value>(contents)
            .expect("Script meta was invalid JSON"),
        _ => panic!("Script meta was not a file"),
    };
    assert_eq!(
        script_meta["properties"]["Disabled"],
        serde_json::json!({"Bool": true})
    );
}

#[test]
fn conversion_exports_non_script_subtrees_as_binary_models() {
    let source = r#"<roblox version="4">
        <Item class="Folder" referent="RBX0">
            <Properties>
                <string name="Name">Folder</string>
                <bool name="Archivable">false</bool>
            </Properties>
            <Item class="Part" referent="RBX1">
                <Properties>
                    <string name="Name">Part</string>
                    <bool name="Anchored">true</bool>
                </Properties>
            </Item>
        </Item>
    </roblox>"#;

    let tree = rbx_xml::from_str_default(source).expect("couldn't decode model fixture");
    let mut output = VirtualFileSystem::default();
    process_instructions(&tree, &mut output);

    let model = output
        .files
        .get("0000_Folder.rbxm")
        .expect("non-script Folder was not exported as a model");
    let properties = match &model.contents {
        VirtualFileContents::Instance(properties) => properties,
        _ => panic!("exported model was not decoded as an instance"),
    };
    assert_eq!(properties.get("Archivable"), Some(&Variant::Bool(false)));

    let partition = output
        .tree
        .get("Folder")
        .expect("top-level model file was not mounted in the Rojo tree");
    assert_eq!(partition.class_name, None);
    assert_eq!(
        partition
            .path
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned()),
        Some("0000_Folder.rbxm".to_owned())
    );

    let mut captured = CapturedFiles::default();
    process_instructions(&tree, &mut captured);
    let binary_model = captured
        .files
        .get("0000_Folder.rbxm")
        .expect("binary model bytes were not captured");
    let exported = rbx_binary::from_reader(binary_model.as_slice())
        .expect("exported model could not be decoded");
    let folder_ref = exported.root().children()[0];
    let folder = exported
        .get_by_ref(folder_ref)
        .expect("exported Folder instance was missing");
    assert_eq!(
        folder
            .properties
            .iter()
            .find(|(key, _)| key.as_str() == "Archivable")
            .map(|(_, value)| value),
        Some(&Variant::Bool(false))
    );
    let part_ref = folder.children()[0];
    let part = exported
        .get_by_ref(part_ref)
        .expect("nested Part instance was missing");
    assert_eq!(
        part.properties
            .iter()
            .find(|(key, _)| key.as_str() == "Anchored")
            .map(|(_, value)| value),
        Some(&Variant::Bool(true))
    );
}

#[test]
fn conversion_remaps_references_between_exported_model_files() {
    let target_ref = rbx_dom_weak::types::Ref::some(0x1234);
    let tree = WeakDom::new(
        InstanceBuilder::new("DataModel").with_children([
            InstanceBuilder::new("Folder")
                .with_name("SourceFolder")
                .with_child(
                    InstanceBuilder::new("ObjectValue")
                        .with_name("Pointer")
                        .with_property("Value", Variant::Ref(target_ref)),
                ),
            InstanceBuilder::new("Model")
                .with_name("TargetModel")
                .with_child(
                    InstanceBuilder::new("Folder")
                        .with_name("Target")
                        .with_referent(target_ref),
                ),
        ]),
    );

    let mut captured = CapturedFiles::default();
    process_instructions(&tree, &mut captured);

    let source_bytes = captured
        .files
        .get("0000_SourceFolder.rbxm")
        .expect("source Folder model was not exported");
    let source_tree = rbx_binary::from_reader(source_bytes.as_slice())
        .expect("Workspace model could not be decoded");
    let source_folder_ref = source_tree.root().children()[0];
    let source_folder = source_tree
        .get_by_ref(source_folder_ref)
        .expect("source Folder instance was missing");
    let pointer_ref = source_folder.children()[0];
    let pointer = source_tree
        .get_by_ref(pointer_ref)
        .expect("ObjectValue pointer was missing");
    assert!(
        !pointer
            .properties
            .contains_key(&rbx_dom_weak::ustr("Value")),
        "cross-file Ref property should be represented through Rojo target attributes"
    );
    let source_attributes = match pointer.properties.get(&rbx_dom_weak::ustr("Attributes")) {
        Some(Variant::Attributes(attributes)) => attributes,
        _ => panic!("pointer did not receive Rojo reference attributes"),
    };
    let target_id = source_attributes
        .get("Rojo_Target_Value")
        .expect("pointer did not receive a Rojo_Target_Value attribute");

    let target_bytes = captured
        .files
        .get("0001_TargetModel.rbxm")
        .expect("target Model was not exported");
    let target_tree = rbx_binary::from_reader(target_bytes.as_slice())
        .expect("ReplicatedStorage model could not be decoded");
    let target_model_ref = target_tree.root().children()[0];
    let target_model = target_tree
        .get_by_ref(target_model_ref)
        .expect("target Model instance was missing");
    let target_ref = target_model.children()[0];
    let target = target_tree
        .get_by_ref(target_ref)
        .expect("reference target Folder was missing");
    let target_attributes = match target.properties.get(&rbx_dom_weak::ustr("Attributes")) {
        Some(Variant::Attributes(attributes)) => attributes,
        _ => panic!("target did not receive a Rojo ID attribute"),
    };

    assert_eq!(
        target_attributes.get("Rojo_Id"),
        Some(target_id),
        "source and target Rojo reference IDs did not match"
    );
}

#[test]
fn script_with_only_non_script_children_keeps_their_parent_hierarchy() {
    let source = r#"<roblox version="4">
        <Item class="ModuleScript" referent="RBX0">
            <Properties>
                <string name="Name">ModuleScript</string>
                <ProtectedString name="Source"><![CDATA[return {}]]></ProtectedString>
            </Properties>
            <Item class="Model" referent="RBX1">
                <Properties>
                    <string name="Name">Model</string>
                </Properties>
                <Item class="Part" referent="RBX2">
                    <Properties>
                        <string name="Name">Part</string>
                        <bool name="Anchored">true</bool>
                    </Properties>
                </Item>
            </Item>
        </Item>
    </roblox>"#;

    let tree = rbx_xml::from_str_default(source).expect("couldn't decode script hierarchy fixture");
    let mut output = VirtualFileSystem::default();
    process_instructions(&tree, &mut output);

    let partition = output
        .tree
        .get("ModuleScript")
        .expect("top-level script folder was not mounted");
    assert_eq!(
        partition.class_name, None,
        "mounted script folders must take their class from init metadata"
    );
    assert_eq!(
        partition
            .path
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned()),
        Some("ModuleScript".to_owned())
    );

    let script_folder = match &output
        .files
        .get("ModuleScript")
        .expect("script folder was not created")
        .contents
    {
        VirtualFileContents::Vfs(folder) => folder,
        _ => panic!("script folder output was not a directory"),
    };
    assert!(script_folder.files.contains_key("init.lua"));
    assert!(script_folder.files.contains_key("init.meta.json"));
    assert!(script_folder.files.contains_key("0000_Model.rbxm"));
}

#[test]
fn exported_model_preserves_mesh_texture_decal_particle_and_animation_assets() {
    fn find_descendant<'a>(
        tree: &'a WeakDom,
        parent: &'a rbx_dom_weak::Instance,
        name: &str,
    ) -> Option<&'a rbx_dom_weak::Instance> {
        for child_ref in parent.children() {
            let child = tree.get_by_ref(*child_ref)?;
            if child.name == name {
                return Some(child);
            }
            if let Some(found) = find_descendant(tree, child, name) {
                return Some(found);
            }
        }
        None
    }

    let source = fs::read_to_string("test-files/asset-preservation/source.rbxmx")
        .expect("could not read asset preservation fixture");
    let tree =
        rbx_xml::from_str_default(&source).expect("could not decode asset preservation fixture");

    let mut captured = CapturedFiles::default();
    process_instructions(&tree, &mut captured);

    let model_bytes = captured
        .files
        .get("0000_AssetPreservation.rbxm")
        .expect("asset-bearing model was not exported as a binary model");
    let exported = rbx_binary::from_reader(model_bytes.as_slice())
        .expect("exported asset-bearing model could not be decoded");
    let model_ref = exported.root().children()[0];
    let model = exported
        .get_by_ref(model_ref)
        .expect("exported AssetPreservation Model was missing");

    let cases = [
        ("Geometry", "MeshContent", "rbxassetid://1234567890"),
        ("Geometry", "TextureContent", "rbxassetid://2345678901"),
        (
            "SurfaceDecal",
            "TextureContent",
            "rbxasset://textures/SpawnLocation.png",
        ),
        (
            "Sparkles",
            "TextureContent",
            "rbxasset://textures/particles/sparkles_main.dds",
        ),
        ("WalkCycle", "AnimationContent", "rbxassetid://3456789012"),
    ];

    for (instance_name, property_name, expected_uri) in cases {
        let instance = find_descendant(&exported, model, instance_name)
            .unwrap_or_else(|| panic!("exported {instance_name} instance was missing"));
        assert_eq!(
            instance.properties.get(&rbx_dom_weak::ustr(property_name)),
            Some(&Variant::Content(Content::from_uri(expected_uri))),
            "asset property {property_name} on {instance_name} was not preserved"
        );
    }
}

#[test]
fn duplicate_starter_player_children_are_grouped_without_losing_instances() {
    let source = r#"
        <roblox version="4">
          <Item class="StarterPlayer" referent="RBX0">
            <Properties>
              <string name="Name">StarterPlayer</string>
            </Properties>
            <Item class="StarterPlayerScripts" referent="RBX1">
              <Properties>
                <string name="Name">StarterPlayerScripts</string>
              </Properties>
              <Item class="LocalScript" referent="RBX2">
                <Properties>
                  <string name="Name">FirstController</string>
                  <ProtectedString name="Source"><![CDATA[print("first")]]></ProtectedString>
                </Properties>
              </Item>
            </Item>
            <Item class="StarterPlayerScripts" referent="RBX3">
              <Properties>
                <string name="Name">StarterPlayerScripts</string>
              </Properties>
              <Item class="LocalScript" referent="RBX4">
                <Properties>
                  <string name="Name">SecondController</string>
                  <ProtectedString name="Source"><![CDATA[print("second")]]></ProtectedString>
                </Properties>
              </Item>
            </Item>
          </Item>
        </roblox>
    "#;
    let tree = rbx_xml::from_str_default(source)
        .expect("could not decode duplicate StarterPlayer fixture");

    let mut captured = CapturedFiles::default();
    process_instructions(&tree, &mut captured);

    let starter_player = captured
        .tree
        .get("StarterPlayer")
        .expect("StarterPlayer project-tree entry was missing");
    let mount_name = "0000_StarterPlayerScripts__DuplicateInstances";
    let grouped_partition = starter_player
        .children
        .get(mount_name)
        .expect("duplicate StarterPlayer children were not represented in the project tree");
    assert_eq!(
        grouped_partition.path.as_deref(),
        Some(std::path::Path::new(
            "StarterPlayer/0000_StarterPlayerScripts__DuplicateInstances.rbxm"
        ))
    );

    let model_bytes = captured
        .files
        .get("StarterPlayer/0000_StarterPlayerScripts__DuplicateInstances.rbxm")
        .expect("grouped StarterPlayer model file was missing");
    let exported = rbx_binary::from_reader(model_bytes.as_slice())
        .expect("grouped StarterPlayer model could not be decoded");
    let wrapper_ref = exported.root().children()[0];
    let wrapper = exported
        .get_by_ref(wrapper_ref)
        .expect("grouped StarterPlayer wrapper was missing");

    assert_eq!(wrapper.class.as_str(), "Folder");
    assert_eq!(wrapper.name, mount_name);
    assert_eq!(wrapper.children().len(), 2);

    let mut script_names = wrapper
        .children()
        .iter()
        .map(|child_ref| {
            let scripts_container = exported
                .get_by_ref(*child_ref)
                .expect("StarterPlayerScripts instance was missing");
            assert_eq!(scripts_container.class.as_str(), "StarterPlayerScripts");
            assert_eq!(scripts_container.name, "StarterPlayerScripts");
            scripts_container
                .children()
                .iter()
                .map(|script_ref| {
                    exported
                        .get_by_ref(*script_ref)
                        .expect("StarterPlayer LocalScript was missing")
                        .name
                        .clone()
                })
                .next()
                .expect("StarterPlayerScripts did not contain its LocalScript")
        })
        .collect::<Vec<_>>();
    script_names.sort();
    assert_eq!(
        script_names,
        vec!["FirstController".to_owned(), "SecondController".to_owned()]
    );
}

#[test]
fn duplicate_named_siblings_are_grouped_without_renaming_instances() {
    let source = r#"
        <roblox version="4">
          <Item class="ParticleEmitter" referent="RBX0">
            <Properties>
              <string name="Name">ParticleEmitter</string>
            </Properties>
          </Item>
          <Item class="ParticleEmitter" referent="RBX1">
            <Properties>
              <string name="Name">ParticleEmitter</string>
            </Properties>
          </Item>
        </roblox>
    "#;
    let tree =
        rbx_xml::from_str_default(source).expect("could not decode duplicate sibling fixture");

    let mut captured = CapturedFiles::default();
    process_instructions(&tree, &mut captured);

    let model_bytes = captured
        .files
        .get("0000_ParticleEmitter__DuplicateInstances.rbxm")
        .expect("duplicate siblings were not grouped into a model file");
    let exported = rbx_binary::from_reader(model_bytes.as_slice())
        .expect("grouped duplicate model could not be decoded");
    let wrapper_ref = exported.root().children()[0];
    let wrapper = exported
        .get_by_ref(wrapper_ref)
        .expect("duplicate sibling wrapper was missing");

    assert_eq!(wrapper.class.as_str(), "Folder");
    assert_eq!(wrapper.name, "0000_ParticleEmitter__DuplicateInstances");
    assert_eq!(wrapper.children().len(), 2);
    for child_ref in wrapper.children() {
        let child = exported
            .get_by_ref(*child_ref)
            .expect("grouped ParticleEmitter was missing");
        assert_eq!(child.class.as_str(), "ParticleEmitter");
        assert_eq!(child.name, "ParticleEmitter");
    }
}
