use kecc::{Irgen, O1, Optimize, Parse, Translate};
use std::fs;

#[test]
fn optimization_preserves_control_flow_and_escaping_memory() {
    let cases = [
        (
            "diamond",
            "int main(void) { int x=13; int a=x+7; if(x>2) { int b=x+7; a=b+2; } else { int b=x+7; a=b-2; } return a; }",
            22,
        ),
        (
            "loop",
            "int main(void) { int sum=0; for(int i=0;i<20;i=i+1) sum=sum+i; return sum; }",
            190,
        ),
        (
            "nested",
            "int main(void) { int s=0; for(int i=0;i<5;i=i+1) for(int j=0;j<4;j=j+1) { if(j==2) continue; s=s+i+j; } return s; }",
            50,
        ),
        (
            "escape",
            "void change(int *p) { *p=42; } int main(void) { int x=1; change(&x); return x; }",
            42,
        ),
        (
            "lazy",
            "int main(void) { int x=0; int a=0 && ++x; int b=1 || ++x; int c=1 ? 7 : ++x; return x+a+b+c; }",
            8,
        ),
        (
            "switch",
            "int main(void) { int x=3; int y=0; switch(x) { case 1: { y=5; break; } case 3: { y=17; break; } default: { y=2; break; } } return y; }",
            17,
        ),
        (
            "backedge",
            "int main(void) { int a=1; int b=2; int i=0; while(i<8) { int t=a; a=b; b=t+b; i=i+1; } return a; }",
            55,
        ),
        (
            "calls",
            "int bump(int *p) { *p=*p+1; return *p; } int main(void) { int x=0; int a=bump(&x); int b=bump(&x); return a*10+b+x; }",
            14,
        ),
    ];
    let directory = tempfile::tempdir().unwrap();
    for (name, source, expected) in cases {
        let path = directory.path().join(format!("{name}.c"));
        fs::write(&path, source).unwrap();
        let unit = Parse.translate(&path.as_path()).unwrap();
        let mut ir = Irgen::default().translate(&unit).unwrap();
        let original = kecc::ir::interp(&ir, Vec::new()).unwrap();
        assert_eq!(original.get_int().unwrap().0, expected, "before: {name}");
        let _changed = O1::default().optimize(&mut ir);
        let optimized = kecc::ir::interp(&ir, Vec::new()).unwrap();
        assert_eq!(optimized.get_int().unwrap().0, expected, "after: {name}");
        assert!(!O1::default().optimize(&mut ir), "fixed point: {name}");
    }
}
