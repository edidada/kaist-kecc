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
    ];
    for (index, source) in cases.iter().enumerate() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(format!("case_{index}.c"));
        fs::write(&path, source).unwrap();
        println!("independent case {index}");
        kecc::test_irgen(&path);
    }
}
