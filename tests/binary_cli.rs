#![cfg(feature = "cli")]

use std::{
    fs,
    process::Command,
};

#[test]
fn binary_model_input_runs_through_the_cli_end_to_end() {
    let source = fs::read_to_string("test-files/complex-tool-hierarchy/source.rbxmx")
        .expect("could not read complex hierarchy fixture");
    let tree = rbx_xml::from_str_default(&source)
        .expect("could not decode complex hierarchy XML fixture");

    let mut binary = Vec::new();
    rbx_binary::to_writer(&mut binary, &tree, tree.root().children())
        .expect("could not encode complex hierarchy fixture as binary");

    let temporary_root = std::env::temp_dir().join(format!(
        "rbxlx-to-rojo-binary-cli-{}",
        std::process::id()
    ));
    let output_root = temporary_root.join("output");
    let input_path = temporary_root.join("complex-tool-hierarchy.rbxm");

    let _ = fs::remove_dir_all(&temporary_root);
    fs::create_dir_all(&output_root).expect("could not create temporary output directory");
    fs::write(&input_path, binary).expect("could not write binary model fixture");

    let result = Command::new(env!("CARGO_BIN_EXE_rbxlx-to-rojo"))
        .arg(&input_path)
        .arg(&output_root)
        .output()
        .expect("could not launch rbxlx-to-rojo CLI");

    assert!(
        result.status.success(),
        "binary CLI conversion failed\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );

    let project_root = output_root.join("complex-tool-hierarchy");
    let project_path = project_root.join("default.project.json");
    let project_contents =
        fs::read_to_string(&project_path).expect("CLI did not create default.project.json");
    let project: serde_json::Value =
        serde_json::from_str(&project_contents).expect("CLI generated invalid project JSON");

    assert!(
        project["tree"]["ComplexTrainingTool"]["$path"].is_string(),
        "binary CLI output did not mount the top-level Tool in the project tree"
    );

    let source_root = project_root.join("src/ComplexTrainingTool");
    for relative_path in [
        "init.meta.json",
        "0000_Handle.rbxm",
        "ClientSystems/init.meta.json",
        "ClientSystems/ClientController.client.lua",
        "ClientSystems/Shared/ToolConfig.lua",
        "ServerSystems/ServerController.server.lua",
        "Effects/init.meta.json",
        "Effects/EffectController.lua",
    ] {
        assert!(
            source_root.join(relative_path).is_file(),
            "binary CLI conversion did not generate expected file: {relative_path}"
        );
    }

    let log_path = output_root.join("rbxlx-to-rojo.log");
    let log = fs::read_to_string(&log_path).expect("CLI did not create its conversion log");
    assert!(
        log.contains("Conversion complete."),
        "conversion log did not record successful completion"
    );

    fs::remove_dir_all(&temporary_root).expect("could not clean up temporary test directory");
}
