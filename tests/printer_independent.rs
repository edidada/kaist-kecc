use std::fs;
use std::process::Command;

use kecc::{IsEquiv, Parse, Translate, write};

#[test]
fn supported_syntax_roundtrip_and_native_result() {
    let cases = [
        "int main(void) { return (17 - (6 - 2)) * 3; }",
        "int main(void) { int a=2,b=3,c=4; return a + b * c == 14 ? 71 : 99; }",
        "int main(void) { int a[3]={2,4,6}; int *p=a; return *(p+1)+a[2]; }",
        "int main(void) { const int x=7; const int *p=&x; return *p; }",
        "int main(void) { int x=1; int * const p=&x; *p=9; return x; }",
        "struct P { int x; int y; }; int main(void) { struct P p={3,5}; struct P *q=&p; return p.x+q->y; }",
        "typedef unsigned long U; int main(void) { U n=0x20UL; return (int)(n>>2); }",
        "int main(void) { int x=3; return x++ + 10; }",
        "int main(void) { int s=0; for(int i=0;i<9;i++) { if(i==3) continue; s+=i; } return s; }",
        "int main(void) { int i=0; do { ++i; } while(i<5); while(i<8) i++; return i; }",
        "int main(void) { int x=2; switch(x) { case 1: { x=10; break; } case 2: { x=20; break; } default: { x=30; break; } } return x; }",
        "int f(int x) { return x*2; } int main(void) { int (*p)(int)=f; return p(9); }",
        "int main(void) { int a[2][3]={{1,2,3},{4,5,6}}; return a[1][2]; }",
        "int main(void) { double x=0x1.8p+1; float y=2.5f; return (int)(x+y); }",
        r"int main(void) { return '\n' + sizeof(int) + _Alignof(int); }",
        "int main(void) { int a=1,b=2; return (a=3,b+=a,a+b); }",
    ];
    for (index, source) in cases.iter().enumerate() {
        let directory = tempfile::tempdir().unwrap();
        let original = directory.path().join("original.c");
        let printed = directory.path().join("printed.c");
        fs::write(&original, source).unwrap();
        let ast = Parse.translate(&original).unwrap();
        let mut output = Vec::new();
        write(&ast, &mut output).unwrap();
        fs::write(&printed, &output).unwrap();
        let reparsed = Parse.translate(&printed).unwrap();
        assert!(
            ast.is_equiv(&reparsed),
            "case {index}: {}",
            String::from_utf8_lossy(&output)
        );
        let mut statuses = Vec::new();
        for (name, path) in [("original", &original), ("printed", &printed)] {
            let executable = directory.path().join(name);
            let compilation = Command::new("cc")
                .arg("-std=c11")
                .arg("-fsigned-char")
                .arg(path)
                .arg("-o")
                .arg(&executable)
                .output()
                .unwrap();
            assert!(
                compilation.status.success(),
                "case {index}: {}",
                String::from_utf8_lossy(&compilation.stderr)
            );
            statuses.push(Command::new(executable).status().unwrap().code());
        }
        assert_eq!(statuses[0], statuses[1], "case {index}");
    }
}
