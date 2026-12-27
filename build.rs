/**
 * Compile the icon resource into the `oraflow` program.
 */
fn main() {
    println!("cargo:rerun-if-changed=assets/oraflow.ico");
    embed_resource::compile_for("assets/oraflow.rc", ["oraflow"], embed_resource::NONE)
        .manifest_required()
        .expect("the app icon could not be added");
}
