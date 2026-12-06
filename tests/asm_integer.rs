use std::path::Path;
#[test]
fn integer_control_flow_and_parallel_copies() {
    for name in [
        "hello_main",
        "bitwise",
        "cmp",
        "fibonacci",
        "gcd",
        "for_continue_break",
        "lost_copy",
        "swap",
        "pointer",
        "cond_and_loop",
    ] {
        println!("integer assembly: {name}");
        kecc::test_asmgen(Path::new(&format!("examples/opt/{name}.ir")));
    }
}
