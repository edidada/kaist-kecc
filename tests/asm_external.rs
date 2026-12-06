use kecc::{Asmgen, Irgen, Parse, Translate};
use std::{fs, process::Command};

#[test]
fn gcc_bidirectional_linkage() {
    let declarations = "struct Pair { long a; long b; }; struct Big { long a; long b; long c; }; long sum(long a,long b,long c,long d,long e,long f,long g,long h,long i,long j); double mixed(int a,double b,int c,float d); struct Pair pair(struct Pair p); struct Big big(struct Big p);";
    let implementation = "long sum(long a,long b,long c,long d,long e,long f,long g,long h,long i,long j) { return a+b+c+d+e+f+g+h+i+j; } double mixed(int a,double b,int c,float d) { return a+b+c+d; } struct Pair pair(struct Pair p) { p.a=p.a+7; return p; } struct Big big(struct Big p) { p.c=p.c+11; return p; }";
    let driver = "int main(void) { struct Pair p={17,23}; struct Big b={1,2,3}; struct Pair q=pair(p); struct Big c=big(b); return !(sum(1,2,3,4,5,6,7,8,9,10)==55 && mixed(3,4.5,6,2.5f)==16.0 && q.a==24 && q.b==23 && p.a==17 && c.a==1 && c.b==2 && c.c==14 && b.c==3); }";
    let declarations = format!(
        "{declarations} struct One {{ float f; }}; struct Two {{ float a; float b; }}; struct Mixed {{ float f; int i; }}; struct Nested {{ double a[2]; }}; struct One one(struct One p); struct Two two(struct Two p); struct Mixed fm(struct Mixed p); struct Nested nested(struct Nested p); float pressure(double a,double b,double c,double d,double e,double f,double g,struct Two p,float tail); float exhausted(long a,long b,long c,long d,long e,long f,long g,long h,struct Mixed p);"
    );
    let implementation = format!(
        "{implementation} struct One one(struct One p) {{ p.f=p.f+1.5f; return p; }} struct Two two(struct Two p) {{ p.a=p.a+2.0f; p.b=p.b+3.0f; return p; }} struct Mixed fm(struct Mixed p) {{ p.f=p.f+4.0f; p.i=p.i+5; return p; }} struct Nested nested(struct Nested p) {{ p.a[0]=p.a[0]+6.0; p.a[1]=p.a[1]+7.0; return p; }} float pressure(double a,double b,double c,double d,double e,double f,double g,struct Two p,float tail) {{ return a+b+c+d+e+f+g+p.a+p.b+tail; }} float exhausted(long a,long b,long c,long d,long e,long f,long g,long h,struct Mixed p) {{ return a+b+c+d+e+f+g+h+p.f+p.i; }}"
    );
    let driver = driver.replace("return !(", "struct One x={2.5f}; struct One y=one(x); struct Two t={1.0f,2.0f}; struct Two u=two(t); struct Mixed m={3.0f,4}; struct Mixed n=fm(m); struct Nested v={{8.0,9.0}}; struct Nested w=nested(v); return !(y.f==4.0f && u.a==3.0f && u.b==5.0f && n.f==7.0f && n.i==9 && w.a[0]==14.0 && w.a[1]==16.0 && pressure(1.0,2.0,3.0,4.0,5.0,6.0,7.0,t,8.0f)==39.0f && exhausted(1,2,3,4,5,6,7,8,m)==43.0f && ");
    for (direction, generated, native) in [
        ("gcc-caller", implementation.as_str(), driver.as_str()),
        ("gcc-callee", driver.as_str(), implementation.as_str()),
    ] {
        println!("external ABI: {direction}");
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("generated.c");
        fs::write(&source, format!("{declarations}\n{generated}")).unwrap();
        let unit = Parse.translate(&source.as_path()).unwrap();
        let ir = Irgen::default().translate(&unit).unwrap();
        let assembly = Asmgen::default().translate(&ir).unwrap();
        let assembly_path = directory.path().join("generated.S");
        kecc::write(&assembly, &mut fs::File::create(&assembly_path).unwrap()).unwrap();
        let native_path = directory.path().join("native.c");
        fs::write(&native_path, format!("{declarations}\n{native}")).unwrap();
        let executable = directory.path().join("linked");
        let output = Command::new("riscv64-linux-gnu-gcc")
            .args(["-static", "-O2"])
            .arg(&native_path)
            .arg(&assembly_path)
            .arg("-o")
            .arg(&executable)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{direction}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let output = Command::new("timeout")
            .args(["10s", "qemu-riscv64-static"])
            .arg(&executable)
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(),
            Some(0),
            "{direction}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
