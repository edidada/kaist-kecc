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

#[test]
fn original_merge_fixture() {
    kecc::test_opt(
        &Path::new("examples/simplify_cfg/merge.input.ir"),
        &Path::new("examples/simplify_cfg/merge.output.ir"),
        &mut kecc::FunctionPass::<kecc::SimplifyCfgMerge>::default(),
    );
}
#[test]
fn original_empty_fixture() {
    kecc::test_opt(
        &Path::new("examples/simplify_cfg/empty.input.ir"),
        &Path::new("examples/simplify_cfg/empty.output.ir"),
        &mut kecc::FunctionPass::<kecc::SimplifyCfgEmpty>::default(),
    );
}
