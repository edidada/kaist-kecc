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

#[test]
fn narrow_integer_register_and_stack_contract() {
    let source = "long probe_u32(unsigned int x); long probe_u8(unsigned char x); long probe_u16(unsigned short x); long probe_i8(signed char x); long probe_stack(long a,long b,long c,long d,long e,long f,long g,long h,unsigned int x); long probe_return(void); unsigned int external_u32(void); unsigned int result(void) { return 0x80000001U; } int main(void) { return !(probe_u32(0x80000001U)==1 && probe_u8(255)==1 && probe_u16(65535)==1 && probe_i8(-1)==1 && probe_stack(1,2,3,4,5,6,7,8,0xffffffffU)==1 && probe_return()==1 && external_u32()==0x80000001U); }";
    let probes = r#"
.text
.globl probe_u32
probe_u32:
  li t0, -2147483647
  xor a0, a0, t0
  seqz a0, a0
  ret
.globl probe_u8
probe_u8:
  li t0, 255
  xor a0, a0, t0
  seqz a0, a0
  ret
.globl probe_u16
probe_u16:
  li t0, 65535
  xor a0, a0, t0
  seqz a0, a0
  ret
.globl probe_i8
probe_i8:
  li t0, -1
  xor a0, a0, t0
  seqz a0, a0
  ret
.globl probe_stack
probe_stack:
  ld a0, 0(sp)
  li t0, -1
  xor a0, a0, t0
  seqz a0, a0
  ret
.globl probe_return
probe_return:
  addi sp, sp, -16
  sd ra, 8(sp)
  call result
  li t0, -2147483647
  xor a0, a0, t0
  seqz a0, a0
  ld ra, 8(sp)
  addi sp, sp, 16
  ret
.globl external_u32
external_u32:
  li a0, -2147483647
  ret
"#;
    let directory = tempfile::tempdir().unwrap();
    let source_path = directory.path().join("narrow.c");
    fs::write(&source_path, source).unwrap();
    let unit = Parse.translate(&source_path.as_path()).unwrap();
    let ir = Irgen::default().translate(&unit).unwrap();
    let assembly = Asmgen::default().translate(&ir).unwrap();
    let assembly_path = directory.path().join("generated.S");
    kecc::write(&assembly, &mut fs::File::create(&assembly_path).unwrap()).unwrap();
    let probes_path = directory.path().join("probes.S");
    fs::write(&probes_path, probes).unwrap();
    let executable = directory.path().join("linked");
    let output = Command::new("riscv64-linux-gnu-gcc")
        .arg("-static")
        .arg(&assembly_path)
        .arg(&probes_path)
        .arg("-o")
        .arg(&executable)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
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
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
