//! `vendetta-provision-podman`: sandboxes as rootless Podman containers,
//! through the CLI subset Docker shares (`vendetta_provision::oci`).

fn main() {
    vendetta_provision::run(&vendetta_provision::oci::Oci::new(
        vendetta_provision::oci::Kind::Podman,
    ))
}
