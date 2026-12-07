use std::fs;
#[test]
fn source_level_abi_and_aggregate_regressions() {
    let cases = [
        (
            "stack_args",
            "long sum(long a,long b,long c,long d,long e,long f,long g,long h,long i,long j) { return a+b+c+d+e+f+g+h+i+j; } int main(void) { return (int)sum(1,2,3,4,5,6,7,8,9,10); }",
        ),
        (
            "mixed",
            "double calc(int a,double b,int c,float d) { return a+b+c+d; } int main(void) { return (int)calc(3,4.5,6,2.5f); }",
        ),
        (
            "small_return",
            "struct Pair { long a; long b; }; struct Pair make(long a,long b) { struct Pair p={a,b}; return p; } int main(void) { struct Pair p=make(17,23); return (int)(p.a+p.b); }",
        ),
        (
            "big_value",
            "struct Big { long a; long b; long c; }; struct Big step(struct Big p) { p.a=p.a+10; return p; } int main(void) { struct Big x={1,2,3}; struct Big y=step(x); return (int)(x.a+y.a+y.b+y.c); }",
        ),
        (
            "array_global",
            "int a[5]={2,3}; int main(void) { int s=0; for(int i=0;i<5;i=i+1) s=s+a[i]; return s; }",
        ),
        (
            "frame",
            "int main(void) { int a[700]; a[0]=11; a[699]=19; return a[0]+a[699]; }",
        ),
        (
            "float_truth",
            "int main(void) { double x=0.5; double y=-0.25; return (int)(x+y)+((x!=0.0)?7:3)+((y<0.0)?11:0); }",
        ),
        (
            "huge_aggregate",
            "struct Huge { int x[600]; }; struct Huge step(struct Huge p) { p.x[599]=p.x[599]+7; return p; } int main(void) { struct Huge a={0}; a.x[0]=11; a.x[599]=19; struct Huge b=step(a); return a.x[599]+b.x[599]+b.x[0]; }",
        ),
        (
            "elided_rows",
            "int main(void) { int a[2][3]={1,2,3,4}; return a[0][2]+a[1][0]+a[1][1]+a[1][2]; }",
        ),
        (
            "elided_struct",
            "struct P { int a[2]; int tail; }; int main(void) { struct P p={1,2,3}; return p.a[0]+p.a[1]+p.tail; }",
        ),
        (
            "global_rows",
            "int a[2][3]={1,2,3,4}; int main(void) { return a[0][2]+a[1][0]+a[1][1]+a[1][2]; }",
        ),
        (
            "global_struct",
            "struct S { int a[2]; int tail; }; struct S s={1,2,3}; int main(void) { return s.a[0]+s.a[1]+s.tail; }",
        ),
        (
            "global_zero",
            "struct S { int a[600]; }; struct S s={0}; int main(void) { return s.a[0]+s.a[599]; }",
        ),
        (
            "global_mixed_braces",
            "int a[2][3]={{1},2,3}; int scalar={7}; int main(void) { return a[0][0]+a[0][1]+a[1][0]+a[1][1]+a[1][2]+scalar; }",
        ),
        (
            "global_float",
            "struct S { float a[2]; double tail; }; struct S s={1.5f,2.5f,3.0}; int main(void) { return (int)(s.a[0]+s.a[1]+s.tail); }",
        ),
        (
            "recursion",
            "int f(int n) { if(n<2) return 1; return n*f(n-1); } int main(void) { return f(5); }",
        ),
    ];
    let directory = tempfile::tempdir().unwrap();
    for (name, source) in cases {
        println!("independent end-to-end: {name}");
        let path = directory.path().join(format!("{name}.c"));
        fs::write(&path, source).unwrap();
        kecc::test_end_to_end(&path);
    }
}
