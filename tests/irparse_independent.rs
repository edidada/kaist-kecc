use kecc::{IrParse, Translate, write};
use std::fs;

#[test]
fn text_roundtrips_preserve_anonymous_allocations_and_full_width_constants() {
    let directory = tempfile::tempdir().unwrap();
    let cases = [
        "fun i32 @main () { init: bid: b0 allocations: %l0:i32 block b0: %b0:i0:unit = store 19:i32 %l0:i32* %b0:i1:i32 = load %l0:i32* ret %b0:i1:i32 }",
        "fun u128 @wide () { init: bid: b0 allocations: block b0: ret 340282366920938463463374607431768211455:u128 }",
        "fun i32 @dead () { init: bid: b0 allocations: block b0: <unreachable> ; error state\n }",
        "fun i32 @dead () { init: bid: b0 allocations: block b0: unreachable }",
        "fun f64 @negative () { init: bid: b0 allocations: block b0: ret -0.125:f64 }",
    ];
    for (index, source) in cases.into_iter().enumerate() {
        let path = directory.path().join(format!("{index}.ir"));
        fs::write(&path, source).unwrap();
        let expected = IrParse::default().translate(&path).unwrap();
        let mut bytes = Vec::new();
        write(&expected, &mut bytes).unwrap();
        let printed = String::from_utf8(bytes).unwrap();
        for text in [printed.clone(), printed.replace('\n', "\r\n")] {
            fs::write(&path, text).unwrap();
            let actual = IrParse::default().translate(&path).unwrap();
            assert_eq!(expected, actual, "case {index}");
        }
    }
}
