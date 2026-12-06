use kecc::{Asmgen, Irgen, Parse, Translate};
use std::{fs, process::Command};

#[test]
fn gcc_bidirectional_linkage() {
    let declarations = "struct Pair { long a; long b; }; struct Big { long a; long b; long c; }; long sum(long a,long b,long c,long d,long e,long f,long g,long h,long i,long j); double mixed(int a,double b,int c,float d); struct Pair pair(struct Pair p); struct Big big(struct Big p);";
    let implementation = "long sum(long a,long b,long c,long d,long e,long f,long g,long h,long i,long j) { return a+b+c+d+e+f+g+h+i+j; } double mixed(int a,double b,int c,float d) { return a+b+c+d; } struct Pair pair(struct Pair p) { p.a=p.a+7; return p; } struct Big big(struct Big p) { p.c=p.c+11; return p; }";
    let driver = "int main(void) { struct Pair p={17,23}; struct Big b={1,2,3}; struct Pair q=pair(p); struct Big c=big(b); return !(sum(1,2,3,4,5,6,7,8,9,10)==55 && mixed(3,4.5,6,2.5f)==16.0 && q.a==24 && q.b==23 && p.a==17 && c.a==1 && c.b==2 && c.c==14 && b.c==3); }";
    for (direction, generated, native) in [
        ("gcc-caller", implementation, driver),
        ("gcc-callee", driver, implementation),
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
