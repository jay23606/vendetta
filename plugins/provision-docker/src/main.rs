//! `vendetta-provision-docker`: sandboxes as rootful Docker containers.

fn main() {
    vendetta_provision::run(&vendetta_provision::oci::Oci::new(
        vendetta_provision::oci::Kind::Docker,
    ))
}
