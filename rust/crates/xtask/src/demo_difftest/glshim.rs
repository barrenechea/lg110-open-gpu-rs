//! Compares `demos/GLSHIM.c` with its port. One X11 and EGL program runs under each shim.

use std::error::Error;
use std::fs;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::process::ExitStatusExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::{
    CORE_DISPLAY, CORNER, EGL_LIBRARY, EXT_DISPLAY, Launch, NULL_CALL_EXIT, OTHER_FAULT_EXIT,
    Outcome, Profile, Programs, Stubs, Variable, X11_LIBRARY, break_libraries, build_port,
    build_program, build_reference, copy_libraries, hide_symbols, link_stub,
};
use crate::libdrm_abi::library_exports;
use crate::winsys_difftest::Target;
use crate::{Paths, capture_stdout};

pub(super) const NAME: &str = "glshim";
const SIGSEGV: i32 = 11;
const SOURCE: &str = "demos/GLSHIM.c";
const APP: &str = include_str!("../demo_app_glshim.c");

const SMALL_SHOW: &[Variable] = &[
    ("GLSHIM_SHOW", b"1"),
    ("GLSHIM_W", b"64"),
    ("GLSHIM_H", b"48"),
];
const EVERY_FRAME: &[Variable] = &[("GLSHIM_EVERY", b"1"), ("APP_FRAMES", b"36")];
const VERIFY_EVERY_SEVEN: &[Variable] = &[("GLSHIM_VERIFY", b"1"), ("GLSHIM_VEVERY", b"7")];

struct PackState {
    environment: &'static [Variable],
    kept: &'static [LineCount<'static>],
}

#[derive(Debug, Clone, Copy)]
enum Reference {
    Prints(&'static [LineCount<'static>]),
    PrintsOnHost(&'static [LineCount<'static>]),
    Faults,
    Unstable,
}

#[derive(Debug, Clone, Copy)]
struct Fix {
    environment: &'static [Variable],
    port: &'static [LineCount<'static>],
    reference: Reference,
}

type LineCount<'a> = (&'a str, usize);

#[derive(Debug, Clone, Copy)]
enum Libraries {
    Full,
    BrokenEgl,
    Without(&'static [&'static str]),
}

#[derive(Debug, Clone, Copy)]
enum Dump {
    No,
    File,
    InMissingFolder,
    FullDevice,
}

#[derive(Debug, Clone, Copy)]
struct Case {
    name: &'static str,
    base: &'static str,
    libraries: Libraries,
    groups: &'static [&'static [Variable]],
    dump: Dump,
    wanted: &'static [&'static str],
    absent: &'static [&'static str],
}

impl Case {
    const PLAIN: Self = Self {
        name: "plain",
        base: "",
        libraries: Libraries::Full,
        groups: &[],
        dump: Dump::No,
        wanted: &[
            "the caller of dlsym is the app\n",
            "egl 1, global 1\n",
            "eglBindAPI is in libEGL.so.1\neglBindAPI is in libGLESv2.so.2\n",
            "plain 1 0\n",
            "null name 0\n",
            "attribute 0x302e: 1, 0x3074\n",
            "v4 ready hook_dlsym=on plat=surfaceless pbuf=800x600 show=0 every=2\n",
            "visual 1 0x1234567 2 30 4 0x3ff00000 0xffc00 0x3ff 1024 30\n",
        ],
        absent: &["XPutImage"],
    };
    const SHOW: Self = Self {
        name: "show",
        base: "plain",
        groups: &[SMALL_SHOW],
        wanted: &["XPutImage 1 0x1c0000a", "swap 4: 1\n"],
        absent: &[],
        ..Self::PLAIN
    };
    const ON_PLAIN: Self = Self {
        base: "plain",
        absent: &[],
        ..Self::PLAIN
    };
    const ON_SHOW: Self = Self {
        base: "show",
        ..Self::SHOW
    };
    const NO_COPY: Self = Self {
        absent: &["XPutImage"],
        ..Self::ON_SHOW
    };
    const VERIFY: Self = Self {
        base: "verify equal",
        ..Self::SHOW
    };
    const SIZE: Self = Self {
        base: "dump",
        dump: Dump::File,
        ..Self::SHOW
    };
}

const CASES: &[Case] = &[
    Case::PLAIN,
    Case {
        name: "core display entry only",
        libraries: Libraries::Without(&[EXT_DISPLAY]),
        wanted: &["plat=surfaceless"],
        absent: &["EXT eglGetPlatformDisplay"],
        ..Case::ON_PLAIN
    },
    Case {
        name: "platform display and window",
        groups: &[&[("APP_PLATFORM", b"x11")]],
        wanted: &[
            "eglGetPlatformDisplay(0x31d5,0x200100000)",
            "x11win=0x1c0000a",
        ],
        ..Case::ON_PLAIN
    },
    Case {
        name: "window config",
        groups: &[&[("APP_CONFIG", b"window"), ("STUB_ATTRIBUTES", b"2")]],
        wanted: &["size=1 0x3033=1027 0x3024=8\n"],
        ..Case::ON_PLAIN
    },
    Case {
        name: "two surface types",
        groups: &[&[("APP_CONFIG", b"twice"), ("STUB_ATTRIBUTES", b"3")]],
        wanted: &[
            "WINDOW->PBUFFER\n[glshim] chooseConfig WINDOW->PBUFFER\n",
            "size=1 0x3033=1 0x3024=8 0x3033=3\n",
        ],
        ..Case::ON_PLAIN
    },
    Case {
        name: "no config list",
        groups: &[&[("APP_CONFIG", b"null")]],
        absent: &["chooseConfig "],
        wanted: &["choose 1, 1 configs\n"],
        ..Case::ON_PLAIN
    },
    Case {
        name: "visual found",
        groups: &[&[("STUB_VISUAL", b"1")]],
        wanted: &["visual 1 0x77 1 15 0 "],
        absent: &["XGetVisualInfo("],
        ..Case::ON_PLAIN
    },
    Case {
        name: "visual found without a count",
        base: "visual found",
        groups: &[&[("STUB_VISUAL", b"1"), ("APP_NULL_COUNT", b"1")]],
        wanted: &["no count 0x1234567\n"],
        ..Case::ON_PLAIN
    },
    Case {
        name: "display asked while libEGL loads",
        groups: &[&[("STUB_LOADING", b"1")]],
        wanted: &["early display 0\n", "plat=surfaceless"],
        ..Case::ON_PLAIN
    },
    Case {
        name: "300 frames",
        groups: &[&[("APP_FRAMES", b"300")]],
        wanted: &["frames=300\n"],
        ..Case::ON_PLAIN
    },
    Case::SHOW,
    Case {
        name: "surfaceless",
        groups: &[SMALL_SHOW, &[("APP_PLATFORM", b"surfaceless")]],
        wanted: &[
            "eglGetPlatformDisplay 0x31dd 0x200100000 0x3333=7\n",
            "attribute 0x3030: 1, 0x306a\n",
            "attribute 0x3030: 1, 0x1234567\n",
            "XPutImage 1 ",
        ],
        ..Case::ON_SHOW
    },
    Case {
        name: "surfaceless with a visual",
        base: "surfaceless",
        groups: &[
            SMALL_SHOW,
            &[("APP_PLATFORM", b"surfaceless"), ("STUB_VISUAL", b"1")],
        ],
        wanted: &["attribute 0x3030: 1, 0x306a\n"],
        absent: &["attribute 0x3030: 1, 0x1234567\n", "XPutImage"],
        ..Case::SHOW
    },
    Case {
        name: "default size",
        groups: &[&[("GLSHIM_SHOW", b"1")]],
        wanted: &["pbuf=800x600 show=1 every=2\n", "XPutImage"],
        ..Case::ON_SHOW
    },
    Case {
        name: "every frame",
        groups: &[SMALL_SHOW, EVERY_FRAME],
        ..Case::ON_SHOW
    },
    Case {
        name: "EVERY=0",
        groups: &[SMALL_SHOW, &[("GLSHIM_EVERY", b"0")]],
        wanted: &["every=1\n"],
        ..Case::ON_SHOW
    },
    Case {
        name: "EVERY=-1",
        groups: &[SMALL_SHOW, &[("GLSHIM_EVERY", b"-1")]],
        wanted: &["every=1\n"],
        ..Case::ON_SHOW
    },
    Case {
        name: "SHOW=-1",
        groups: &[SMALL_SHOW, &[("GLSHIM_SHOW", b"-1")]],
        wanted: &["show=-1", "XPutImage"],
        ..Case::ON_SHOW
    },
    Case {
        name: "null display",
        groups: &[SMALL_SHOW, &[("APP_RESET", b"display")]],
        wanted: &["eglGetPlatformDisplay(0x31d5,(nil))", "XPutImage 1 "],
        ..Case::ON_SHOW
    },
    Case {
        name: "null window",
        groups: &[SMALL_SHOW, &[("APP_RESET", b"window")]],
        wanted: &["XPutImage 1 0x1c0000a"],
        ..Case::ON_SHOW
    },
    Case {
        name: "window 0",
        groups: &[SMALL_SHOW, &[("APP_RESET", b"zero")]],
        wanted: &["x11win=0x0)"],
        ..Case::NO_COPY
    },
    Case {
        name: "platform window 0",
        groups: &[SMALL_SHOW, &[("APP_RESET", b"zero-platform")]],
        wanted: &["x11win=0x0)"],
        ..Case::NO_COPY
    },
    Case {
        name: "visual on a second display",
        groups: &[SMALL_SHOW, &[("APP_SECOND", b"visual")]],
        wanted: &[
            "visual 1 0x7654321 1 16 4 0xf800 0x7e0 0x1f 64 16\n",
            "XPutImage 1 ",
        ],
        absent: &["XPutImage 2 "],
        ..Case::ON_SHOW
    },
    Case {
        name: "second platform display",
        groups: &[SMALL_SHOW, &[("APP_SECOND", b"platform")]],
        wanted: &["XPutImage 2 "],
        absent: &["XPutImage 1 "],
        ..Case::ON_SHOW
    },
    Case {
        name: "window after a copy",
        groups: &[SMALL_SHOW, &[("APP_LATE", b"window")]],
        wanted: &["XPutImage 1 0x1c0000a", "XPutImage 1 0x1c0000b"],
        ..Case::ON_SHOW
    },
    Case {
        name: "display after a copy",
        groups: &[SMALL_SHOW, &[("APP_LATE", b"display")]],
        wanted: &["XPutImage 1 0x1c0000a", "XPutImage 2 0x1c0000a"],
        ..Case::ON_SHOW
    },
    Case {
        name: "stderr full",
        groups: &[SMALL_SHOW, &[("APP_STDERR", b"full")]],
        wanted: &["v4 ready", "XPutImage 1 ", "swap 4: 1\n"],
        absent: &["createWindowSurface("],
        ..Case::ON_SHOW
    },
    Case {
        name: "defaults",
        groups: &[
            SMALL_SHOW,
            &[("GLSHIM_VERIFY", b"-1"), ("APP_FRAMES", b"66")],
        ],
        dump: Dump::File,
        wanted: &["XVERIFY frame=36 ", " (frame=64)\n"],
        ..Case::ON_SHOW
    },
    Case {
        name: "verify equal",
        base: "every frame",
        groups: &[SMALL_SHOW, EVERY_FRAME, VERIFY_EVERY_SEVEN],
        wanted: &["XVERIFY frame=34 diffs=0 ok=5 bad=0\n"],
        ..Case::SHOW
    },
    Case {
        name: "VEVERY=0",
        groups: &[
            SMALL_SHOW,
            EVERY_FRAME,
            &[("GLSHIM_VERIFY", b"1"), ("GLSHIM_VEVERY", b"0")],
        ],
        wanted: &["XVERIFY frame=36 diffs=0 ok=2 bad=0\n"],
        ..Case::VERIFY
    },
    Case {
        name: "VEVERY=-1",
        groups: &[
            SMALL_SHOW,
            EVERY_FRAME,
            &[("GLSHIM_VERIFY", b"1"), ("GLSHIM_VEVERY", b"-1")],
        ],
        wanted: &["XVERIFY frame=36 diffs=0 ok=2 bad=0\n"],
        ..Case::VERIFY
    },
    Case {
        name: "verify different",
        groups: &[
            SMALL_SHOW,
            EVERY_FRAME,
            VERIFY_EVERY_SEVEN,
            &[("STUB_IMAGE", b"changed")],
        ],
        wanted: &["diffs=3 firstdiff", "  first@(5,3) sent="],
        ..Case::VERIFY
    },
    Case {
        name: "verify without an image",
        groups: &[
            SMALL_SHOW,
            EVERY_FRAME,
            VERIFY_EVERY_SEVEN,
            &[("STUB_IMAGE", b"none")],
        ],
        wanted: &["XVERIFY XGetImage FAIL\n"],
        ..Case::VERIFY
    },
    Case {
        name: "dump",
        groups: &[SMALL_SHOW, &[("GLSHIM_DUMP_AT", b"2")]],
        dump: Dump::File,
        wanted: &[" (frame=2)\n", "dump of 9229 bytes"],
        ..Case::ON_SHOW
    },
    Case {
        name: "dump to a late folder",
        groups: &[
            SMALL_SHOW,
            &[("GLSHIM_DUMP_AT", b"2"), ("APP_FOLDER_AT", b"2")],
        ],
        dump: Dump::InMissingFolder,
        wanted: &[" (frame=4)\n", "dump of 9229 bytes"],
        ..Case::ON_SHOW
    },
    Case {
        name: "dump to a full device",
        groups: &[SMALL_SHOW, &[("GLSHIM_DUMP_AT", b"2")]],
        dump: Dump::FullDevice,
        wanted: &["SENT-DUMP /dev/full (frame=2)\n", "no dump file\n"],
        ..Case::ON_SHOW
    },
    Case {
        name: "no GC",
        groups: &[SMALL_SHOW, &[("STUB_NO_GC", b"1")]],
        wanted: &["XCreateImage"],
        ..Case::NO_COPY
    },
    Case {
        name: "no image",
        groups: &[SMALL_SHOW, &[("STUB_NO_IMAGE", b"1")]],
        wanted: &["XCreateImage"],
        ..Case::NO_COPY
    },
    Case {
        name: "W=abc",
        groups: &[
            SMALL_SHOW,
            &[("GLSHIM_DUMP_AT", b"2"), ("GLSHIM_W", b"abc")],
        ],
        wanted: &["pbuf=0x48 ", "glReadPixels 0 0 0 48 "],
        ..Case::SIZE
    },
    Case {
        name: "W= 12x",
        groups: &[
            SMALL_SHOW,
            &[("GLSHIM_DUMP_AT", b"2"), ("GLSHIM_W", b" 12x")],
        ],
        wanted: &["pbuf=12x48 "],
        ..Case::SIZE
    },
    Case {
        name: "W=-1",
        groups: &[SMALL_SHOW, &[("GLSHIM_DUMP_AT", b"2"), ("GLSHIM_W", b"-1")]],
        wanted: &["pbuf=-1x48 ", "glReadPixels 0 0 -1 48 "],
        ..Case::SIZE
    },
    Case {
        name: "H=0",
        groups: &[SMALL_SHOW, &[("GLSHIM_DUMP_AT", b"2"), ("GLSHIM_H", b"0")]],
        wanted: &["pbuf=64x0 ", "glReadPixels 0 0 64 0 "],
        ..Case::SIZE
    },
    Case {
        name: "H=-1",
        groups: &[SMALL_SHOW, &[("GLSHIM_DUMP_AT", b"2"), ("GLSHIM_H", b"-1")]],
        wanted: &["pbuf=64x-1 ", "glReadPixels 0 0 64 -1 ", "SENT-DUMP"],
        ..Case::SIZE
    },
    Case {
        name: "no libEGL",
        libraries: Libraries::BrokenEgl,
        wanted: &[
            "dlopen libEGL.so.1 FAIL ",
            "display 0\n",
            "surface 0\n",
            "swap 4: 1\n",
        ],
        absent: &["no glReadPixels", "v4 ready"],
        ..Case::ON_SHOW
    },
    Case {
        name: "display entry through eglGetProcAddress",
        libraries: Libraries::Without(&[CORE_DISPLAY, EXT_DISPLAY]),
        wanted: &[
            "eglGetProcAddress eglGetPlatformDisplayEXT\n",
            "plat=surfaceless",
        ],
        ..Case::ON_PLAIN
    },
    Case {
        name: "no display entry",
        libraries: Libraries::Without(&[CORE_DISPLAY, EXT_DISPLAY]),
        groups: &[&[("STUB_MISSING", EXT_DISPLAY.as_bytes())]],
        wanted: &[
            "plat=MISSING",
            "FATAL no eglGetPlatformDisplay entry\n",
            "display 0\n",
        ],
        ..Case::ON_PLAIN
    },
    Case {
        name: "no eglGetProcAddress",
        libraries: Libraries::Without(&["eglGetProcAddress"]),
        wanted: &["no glReadPixels\n"],
        ..Case::NO_COPY
    },
    Case {
        name: "no eglChooseConfig",
        libraries: Libraries::Without(&["eglChooseConfig"]),
        wanted: &["choose 0, 0 configs\n"],
        ..Case::ON_SHOW
    },
    Case {
        name: "no eglCreatePbufferSurface",
        libraries: Libraries::Without(&["eglCreatePbufferSurface"]),
        wanted: &["surface 0\n"],
        ..Case::ON_SHOW
    },
    Case {
        name: "no eglGetConfigAttrib",
        libraries: Libraries::Without(&["eglGetConfigAttrib"]),
        wanted: &["attribute 0x3024: 0, 0xffffffff\n", "null value 0\n"],
        ..Case::ON_SHOW
    },
    Case {
        name: "no glFinish",
        groups: &[SMALL_SHOW, &[("STUB_MISSING", b"glFinish")]],
        absent: &["\nglFinish\n"],
        ..Case::ON_SHOW
    },
    Case {
        name: "a context without pack parameters",
        groups: &[SMALL_SHOW, &[ES2]],
        wanted: &["GL version [OpenGL ES 2.0 stub]\n", "XPutImage"],
        ..Case::ON_SHOW
    },
    Case {
        name: "a GL ES 1 context",
        groups: &[SMALL_SHOW, &[("STUB_VERSION", b"OpenGL ES-CM 1.1 stub")]],
        wanted: &["GL version [OpenGL ES-CM 1.1 stub]\n", "XPutImage"],
        ..Case::ON_SHOW
    },
    Case {
        name: "no current context",
        groups: &[SMALL_SHOW, &[("STUB_VERSION", b"")]],
        wanted: &["GL version []\n", "XPutImage"],
        ..Case::ON_SHOW
    },
    Case {
        name: "no glReadPixels",
        groups: &[SMALL_SHOW, &[("STUB_MISSING", b"glReadPixels")]],
        wanted: &["no glReadPixels\n"],
        ..Case::NO_COPY
    },
];

const FIXES: &[Fix] = &[
    Fix {
        environment: &[("APP_CONFIG", b"window")],
        port: &[("size=1 0x3033=1027 0x3024=8\n", 1)],
        reference: Reference::Unstable,
    },
    Fix {
        environment: &[("APP_CONFIG", b"caveat")],
        port: &[("size=1 0x3027=12344 0x3024=8 0x3033=1\n", 1)],
        reference: Reference::Unstable,
    },
    Fix {
        environment: &[("APP_CONFIG", b"caveat"), ("STUB_ATTRIBUTES", b"2")],
        port: &[("size=1 0x3027=12344 0x3024=8\n", 1)],
        reference: Reference::Prints(&[("size=1 0x3027=12339 0x1=12344\n", 1)]),
    },
    Fix {
        environment: &[("STUB_EARLY", b"1")],
        port: &[("early 1\n", 1)],
        reference: Reference::PrintsOnHost(&[("early 0\n", 1)]),
    },
    Fix {
        environment: &[("STUB_EARLY_CALL", b"1")],
        port: &[("early attribute 0\n", 1)],
        reference: Reference::Faults,
    },
    Fix {
        environment: &[("APP_CONFIG", b"long")],
        port: &[(" 0x4040=64 0x4041=65 0x3033=1\n", 1)],
        reference: Reference::Prints(&[(" 0x4040=64 0x3033=1\n", 1)]),
    },
    Fix {
        environment: &[
            ("GLSHIM_SHOW", b"1"),
            ("GLSHIM_W", b"2147483647"),
            ("GLSHIM_H", b"1000000"),
        ],
        port: &[("no memory for 2147483647x1000000\n", 1)],
        reference: Reference::Faults,
    },
    Fix {
        environment: &[
            ("GLSHIM_SHOW", b"1"),
            ("GLSHIM_W", b"2147483647"),
            ("GLSHIM_H", b"2147483647"),
        ],
        port: &[("no memory for 2147483647x2147483647\n", 1)],
        reference: Reference::Faults,
    },
    Fix {
        environment: &[
            ("GLSHIM_SHOW", b"1"),
            ("GLSHIM_EVERY", b"1"),
            ("APP_FRAMES", b"1"),
            ("STUB_NESTED_SWAP", b"1"),
        ],
        port: &[
            ("nested swap 1\n", 1),
            ("\nglFinish\n", 2),
            ("XPutImage", 1),
        ],
        reference: Reference::Prints(&[
            ("nested swap 1\n", 1),
            ("\nglFinish\n", 2),
            ("XPutImage", 2),
        ]),
    },
    Fix {
        environment: &[("GLSHIM_SHOW", b"1"), ("STUB_MISSING", b"glPixelStorei")],
        port: &[("no glPixelStorei\n", 1), ("XPutImage", 0)],
        reference: Reference::Prints(&[("XPutImage", 2)]),
    },
    Fix {
        environment: &[("APP_PLATFORM", b"xcb")],
        port: &[
            ("eglGetPlatformDisplay(0x31dc,0x10)->SURFACELESS\n", 1),
            ("attribute 0x3030: 1, 0x306a\n", 1),
        ],
        reference: Reference::Faults,
    },
    Fix {
        environment: &[("APP_NO_MASK", b"1")],
        port: &[("XGetVisualInfo(mask=0x0,tmpl_vid=0x0)", 1)],
        reference: Reference::Prints(&[("XGetVisualInfo(mask=0x0,tmpl_vid=0x21)", 1)]),
    },
    Fix {
        environment: &[("APP_WINDOW", b"xcb")],
        port: &[("(x11win=0x1c0000a)", 1)],
        reference: Reference::Prints(&[("(x11win=0x1111111101c0000a)", 1)]),
    },
];

const ES2: Variable = ("STUB_VERSION", b"OpenGL ES 2.0 stub");
const PACK_STATES: &[PackState] = &[
    PackState {
        environment: &[("APP_PACK", b"alignment")],
        kept: &[("pack 0xd05 is 8\n", 1)],
    },
    PackState {
        environment: &[("APP_PACK", b"row")],
        kept: &[("pack 0xd02 is 65536\n", 1)],
    },
    PackState {
        environment: &[("APP_PACK", b"skip")],
        kept: &[("pack 0xd03 is 2\npack 0xd04 is 3\n", 1)],
    },
    PackState {
        environment: &[("APP_PACK", b"buffer")],
        kept: &[("pack 0x88ed is 5\n", 1)],
    },
    PackState {
        environment: &[
            ("APP_PACK", b"skip"),
            ES2,
            ("STUB_EXTENSIONS", b"GL_OES_a GL_NV_pack_subimage"),
        ],
        kept: &[("pack 0xd03 is 2\npack 0xd04 is 3\n", 1), ("GL refuses", 0)],
    },
    PackState {
        environment: &[
            ("APP_PACK", b"buffer"),
            ES2,
            ("STUB_EXTENSIONS", b"GL_NV_pixel_buffer_object GL_OES_a"),
        ],
        kept: &[("pack 0x88ed is 5\n", 1), ("GL refuses", 0)],
    },
];
const ODD_WIDTH_SHOW: &[Variable] = &[
    ("GLSHIM_SHOW", b"1"),
    ("GLSHIM_W", b"63"),
    ("GLSHIM_H", b"48"),
];

const NO_XLIB_LINES: &[LineCount<'_>] = &[
    (
        "[glshim] no Xlib\neglGetConfigAttrib ok ok 0x3030 1\nattribute 0x3030: 1, 0x306a\n",
        2,
    ),
    ("[glshim] no Xlib\n0 visuals\n", 2),
    ("[glshim] no Xlib\nswap 2: 1\n", 1),
];

fn library_folder(
    paths: &Paths,
    target: Target,
    stubs: &Stubs,
    libraries: Libraries,
) -> Result<PathBuf, Box<dyn Error>> {
    match libraries {
        Libraries::Full => Ok(stubs.full.clone()),
        Libraries::BrokenEgl => break_libraries(&stubs.full, &[EGL_LIBRARY]),
        Libraries::Without(symbols) => {
            hide_symbols(paths, target, &stubs.gl_object, &stubs.full, symbols)
        }
    }
}

fn dump_path(dir: &Path, dump: Dump) -> Option<Vec<u8>> {
    let below = |name: &[u8]| [dir.as_os_str().as_bytes(), b"/", name].concat();
    match dump {
        Dump::No => None,
        Dump::File => Some(below(b"dump\xff.ppm")),
        Dump::InMissingFolder => Some(below(b"late\xff/dump.ppm")),
        Dump::FullDevice => Some(b"/dev/full".to_vec()),
    }
}

fn build_c_shim(paths: &Paths, target: Target, library: &Path) -> Result<(), Box<dyn Error>> {
    let mut cc = Command::new(target.cc(paths));
    cc.args(["-O2", "-shared", "-fPIC", "-idirafter"])
        .arg(paths.sysroot().join("usr/include"))
        .arg(paths.repo.join(SOURCE))
        .arg("-o")
        .arg(library)
        .arg("-ldl");
    capture_stdout(cc)?;
    Ok(())
}

/// Hashes a frame of one color as the stub `XPutImage` does.
fn frame_hash(pixel: [u8; 4], count: usize) -> u64 {
    pixel
        .repeat(count)
        .into_iter()
        .fold(0xcbf2_9ce4_8422_2325, |hash: u64, byte: u8| {
            (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
        })
}

/// Checks how often a run prints each text.
fn check_lines(outcome: &Outcome, wanted: &[LineCount<'_>]) -> Result<(), Box<dyn Error>> {
    let text = outcome.text();
    for (line, count) in wanted {
        if !outcome.status.success() || text.matches(line).count() != *count {
            let status = outcome.status;
            return Err(format!("{status}, not {count} times {line:?}: {text}").into());
        }
    }
    Ok(())
}

fn check_fix(programs: &Programs<'_>, fix: &Fix) -> Result<(), Box<dyn Error>> {
    let run = |launch: &Launch| programs.run(launch, &programs.stubs.full, fix.environment);
    check_lines(&run(&programs.port)?, fix.port).map_err(|err| format!("Rust: {err}"))?;
    let shown = match fix.reference {
        Reference::Prints(lines) => check_lines(&run(&programs.reference)?, lines),
        Reference::PrintsOnHost(lines) if matches!(programs.target, Target::Host) => {
            check_lines(&run(&programs.reference)?, lines)
        }
        Reference::PrintsOnHost(_) | Reference::Unstable => Ok(()),
        Reference::Faults => {
            let outcome = run(&programs.reference)?;
            // The handler of the GL stub may not be installed yet.
            match (outcome.status.code(), outcome.status.signal()) {
                (Some(NULL_CALL_EXIT | OTHER_FAULT_EXIT), _) | (_, Some(SIGSEGV)) => Ok(()),
                _ => Err(format!("no fault: {}", outcome.text()).into()),
            }
        }
    };
    shown.map_err(|err| format!("C does not show the defect: {err}").into())
}

/// Checks that the pack state of the program changes neither the picture nor itself.
fn check_pack_state(programs: &Programs<'_>, state: &PackState) -> Result<(), Box<dyn Error>> {
    let run = |launch: &Launch, extra: &[Variable]| {
        programs.run(
            launch,
            &programs.stubs.full,
            &[ODD_WIDTH_SHOW, extra].concat(),
        )
    };
    let pictures = |outcome: &Outcome| -> Vec<String> {
        let text = outcome.text();
        let lines = text.lines().filter(|line| line.starts_with("XPutImage"));
        lines.map(str::to_owned).collect()
    };
    let expected = pictures(&run(&programs.reference, &[])?);
    if expected.is_empty() {
        return Err("no picture without a pack state".into());
    }
    let port = run(&programs.port, state.environment)?;
    check_lines(&port, state.kept).map_err(|err| format!("Rust: {err}"))?;
    if pictures(&port) != expected {
        return Err(format!("Rust: not the pictures {expected:?}: {}", port.text()).into());
    }
    let reference = run(&programs.reference, state.environment)?;
    if pictures(&reference) == expected {
        return Err(format!("C does not show the defect: {}", reference.text()).into());
    }
    Ok(())
}

fn check_case(
    programs: &Programs<'_>,
    dir: &Path,
    case: &Case,
    outcomes: &[(&str, Outcome)],
) -> Result<Outcome, Box<dyn Error>> {
    let folder = library_folder(
        programs.paths,
        programs.target,
        programs.stubs,
        case.libraries,
    )?;
    let dump = dump_path(dir, case.dump);
    let mut environment: Vec<(&str, &[u8])> = case.groups.concat();
    environment.extend(dump.as_deref().map(|path| ("GLSHIM_DUMP", path)));
    let outcome = programs.compare(&folder, &environment)?;
    let text = outcome.text();
    if let Some(line) = case.wanted.iter().find(|line| !text.contains(*line)) {
        return Err(format!("no {line:?} in {text}").into());
    }
    if let Some(line) = case.absent.iter().find(|line| text.contains(*line)) {
        return Err(format!("{line:?} in {text}").into());
    }
    if let Some((_, base)) = outcomes.iter().find(|(name, _)| *name == case.base) {
        if *base == outcome {
            return Err(format!("same as {:?}", case.base).into());
        }
    } else if !case.base.is_empty() {
        return Err(format!("no earlier case {:?}", case.base).into());
    }
    Ok(outcome)
}

#[derive(Debug)]
struct References {
    app: PathBuf,
    corner: PathBuf,
    shim: PathBuf,
    without_put: PathBuf,
}

impl References {
    fn build(
        paths: &Paths,
        target: Target,
        dir: &Path,
        stubs: &Stubs,
    ) -> Result<Self, Box<dyn Error>> {
        let target_dir = dir.join(target.name());
        let source = target_dir.join("app_glshim.c");
        fs::write(&source, APP)?;
        let app = target_dir.join("app_glshim");
        build_program(paths, target, &source, &app, Some(&stubs.full))?;
        let shim = target_dir.join("glshim.so");
        build_c_shim(paths, target, &shim)?;
        let without_put = copy_libraries(&stubs.full, "no-XPutImage")?;
        let x11 = without_put.join(X11_LIBRARY);
        link_stub(paths, target, &stubs.x11_object, &x11, &["XPutImage"])?;
        Ok(Self {
            app,
            corner: build_reference(paths, target, dir, stubs, &CORNER)?,
            shim,
            without_put,
        })
    }
}

/// Runs every case under the C shim and one build of the port, and returns how many there were.
fn check_build(
    paths: &Paths,
    target: Target,
    dir: &Path,
    stubs: &Stubs,
    references: &References,
    profile: Profile,
) -> Result<usize, Box<dyn Error>> {
    let rust_shim = build_port(paths, target, NAME, profile)?.join("libglshim.so");
    let expected = library_exports(&references.shim)?;
    let actual = library_exports(&rust_shim)?;
    if expected != actual {
        return Err(format!("C exports {expected:?}, Rust {actual:?}").into());
    }

    let run_under_both = |program: &Path| {
        let launch = |shim: &Path| Launch {
            program: program.to_owned(),
            preload: shim.to_owned(),
        };
        Programs {
            paths,
            target,
            stubs,
            reference: launch(&references.shim),
            port: launch(&rust_shim),
        }
    };
    let programs = run_under_both(&references.app);
    let mut outcomes: Vec<(&str, Outcome)> = Vec::new();
    for case in CASES {
        let outcome = check_case(&programs, &dir.join(target.name()), case, &outcomes)
            .map_err(|err| format!("{}: {err}", case.name))?;
        outcomes.push((case.name, outcome));
    }
    for fix in FIXES {
        check_fix(&programs, fix).map_err(|err| format!("{:?}: {err}", fix.environment))?;
    }
    for state in PACK_STATES {
        check_pack_state(&programs, state)
            .map_err(|err| format!("{:?}: {err}", state.environment))?;
    }
    let unread = [("GLSHIM_SHOW", b"1".as_slice()), ("STUB_NO_READ", b"1")];
    let black = format!(" 800 600 {:#x}\n", frame_hash([0, 0, 0, 0xff], 800 * 600));
    let unwritten = programs.run(&programs.port, &stubs.full, &unread)?;
    check_lines(&unwritten, &[(&black, 2)])?;

    let own_framebuffer = [SMALL_SHOW, &[("APP_FRAMEBUFFER", b"1")]].concat();
    let swapped = programs.compare(&stubs.full, &own_framebuffer)?;
    let color = format!(" 64 48 {:#x}\n", frame_hash([0, 0, 0xff, 0xff], 64 * 48));
    check_lines(&swapped, &[(&color, 2)]).map_err(|err| format!("framebuffer: {err}"))?;

    let show = [("GLSHIM_SHOW", b"1".as_slice())];
    let run_without_put = |launch: &Launch| programs.run(launch, &references.without_put, &show);
    check_lines(&run_without_put(&programs.port)?, NO_XLIB_LINES)?;
    let stopped = run_without_put(&programs.reference)?;
    if stopped.status.success() || !stopped.text().contains("undefined symbol: XPutImage") {
        return Err(format!("C without XPutImage: {}", stopped.text()).into());
    }

    let without_x11 = run_under_both(&references.corner);
    let corner = without_x11.compare(&stubs.full, &[("STUB_ATTRIBUTES", b"1")])?;
    if !corner.text().contains("CORNER_DONE") {
        return Err(format!("CORNER under the shims: {}", corner.text()).into());
    }
    Ok(CASES.len() + FIXES.len() + PACK_STATES.len() + 5)
}

/// Compares the C shim with a debug and a release build of the port.
pub(super) fn check(
    paths: &Paths,
    target: Target,
    dir: &Path,
    stubs: &Stubs,
) -> Result<usize, Box<dyn Error>> {
    let references = References::build(paths, target, dir, stubs)?;
    let mut cases = 0;
    for profile in [Profile::Debug, Profile::Release] {
        cases += check_build(paths, target, dir, stubs, &references, profile)
            .map_err(|err| format!("{profile:?} build: {err}"))?;
    }
    Ok(cases)
}
