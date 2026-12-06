use kecc::{FunctionPass, SimplifyCfgConstProp, SimplifyCfgReach};
use std::path::Path;

#[test]
fn original_constant_branch_fixtures() {
    kecc::test_opt(
        &Path::new("examples/simplify_cfg/const_prop.input.ir"),
        &Path::new("examples/simplify_cfg/const_prop.output.ir"),
        &mut FunctionPass::<SimplifyCfgConstProp>::default(),
    );
}

#[test]
fn original_reachability_fixtures() {
    kecc::test_opt(
        &Path::new("examples/simplify_cfg/reach.input.ir"),
        &Path::new("examples/simplify_cfg/reach.output.ir"),
        &mut FunctionPass::<SimplifyCfgReach>::default(),
    );
}
