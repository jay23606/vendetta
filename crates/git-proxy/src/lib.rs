//! A git login served to others' git over a SOCKS socket (`git`). The git
//! proxy plugin serves the admin's git login with it, and the GitHub plugin
//! each person's own, over `vendetta_socket_proxy`.
pub mod git;
