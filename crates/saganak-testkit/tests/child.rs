use saganak_testkit::swarm::{is_child, run_child};

#[test]
fn child_side() {
    if is_child("child_side") {
        assert_eq!(std::env::var("EXTRA").as_deref(), Ok("1"));
        std::process::exit(7);
    }
}

#[test]
fn reruns_a_test_in_a_child() {
    let status = run_child("child_side", &[("EXTRA", "1")])
        .wait()
        .expect("the child ends");
    assert_eq!(status.code(), Some(7));
}
