use std::fs;

#[test]
fn ir_behavior_matches_c_across_control_and_aggregate_cases() {
    let cases = [
        "int main(void) { int x=0; int a=0 && ++x; int b=1 || ++x; return x*10+a+b; }",
        "int main(void) { int x=0; int a=1 ? ++x : (x=99); return a+x; }",
        "int main(void) { int s=0; for(int i=0;i<12;i++){ if(i==3)continue; if(i==9)break; s+=i; } return s; }",
        "int main(void) { int i=0,j=0; do { i++; if(i<3)continue; j+=i; } while(i<5); return j; }",
        "int main(void) { int x=3; return sizeof(x++)==4 && x==3; }",
        "int main(void) { int a[4]={7,9}; return a[0]+a[1]+a[2]+a[3]; }",
        "struct P { int a; int b; }; struct P f(void){ struct P p={4,8}; return p; } int main(void){ return f().b; }",
        "int main(void){ int x=2; switch(x){case 1:{x=10;break;} case 2:{x=20;break;} default:{x=30;break;}} return x; }",
        "int main(void) { int a[2][3]={1,2,3,4}; return a[0][2]+a[1][0]+a[1][1]+a[1][2]; }",
        "struct S { int a[2]; int tail; }; int main(void) { struct S s={1,2,3}; return s.a[0]+s.a[1]+s.tail; }",
        "struct S { int a[600]; }; int main(void) { struct S s={0}; s.a[599]=17; return s.a[0]+s.a[598]+s.a[599]; }",
        "struct P { int a; int b; }; struct S { struct P p; int tail; }; int main(void) { struct P p={2,3}; struct S s={p,9}; return s.p.a+s.p.b+s.tail; }",
        "int main(void) { int n=0; int a[2][2]={++n,2,3}; return n+a[0][0]+a[0][1]+a[1][0]+a[1][1]; }",
        "int a[2][3]={1,2,3,4}; int main(void) { return a[0][2]+a[1][0]+a[1][1]+a[1][2]; }",
        "struct S { int a[2]; int tail; }; struct S s={1,2,3}; int main(void) { return s.a[0]+s.a[1]+s.tail; }",
        "struct S { int a[600]; }; struct S s={0}; int main(void) { return s.a[0]+s.a[599]; }",
        "int a[2][3]={{1},2,3}; int scalar={7}; int main(void) { return a[0][0]+a[0][1]+a[1][0]+a[1][1]+a[1][2]+scalar; }",
        "struct S { float a[2]; double tail; }; struct S s={1.5f,2.5f,3.0}; int main(void) { return (int)(s.a[0]+s.a[1]+s.tail); }",
    ];
    for (index, source) in cases.iter().enumerate() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(format!("case_{index}.c"));
        fs::write(&path, source).unwrap();
        println!("independent case {index}");
        kecc::test_irgen(&path);
    }
}

#[test]
fn excess_global_initializer_is_rejected() {
    use kecc::{Irgen, Parse, Translate};
    for source in [
        "int a[2]={1,2,3}; int main(void){return 0;}",
        "struct S { int x; }; struct S s={1,2}; int main(void){return 0;}",
        "int a[1][2]={{1,2,3}}; int main(void){return 0;}",
    ] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("excess.c");
        fs::write(&path, source).unwrap();
        let unit = Parse.translate(&path.as_path()).unwrap();
        assert!(Irgen::default().translate(&unit).is_err());
    }
}
