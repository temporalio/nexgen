"""Regenerate the binary check plugin wire types with Buf and Prost."""

from pathlib import Path
import shutil
import subprocess
import tempfile


OUTPUT = Path(__file__).resolve().parent
BUFPLUGIN = "buf.build/bufbuild/bufplugin:538130002972471a9821aacb5a4b70f4"
PLUGINRPC = "buf.build/pluginrpc/pluginrpc:cf42259fcbfc468989149b71f096cdb2"


def build_image(module, image, *types):
    subprocess.run(
        [
            "buf", "build", module, "--as-file-descriptor-set", "--exclude-source-info",
            "--type", ",".join(types), "-o", str(image),
        ],
        check=True,
    )


def main():
    with tempfile.TemporaryDirectory(prefix="nexgen-buf-wire-") as directory:
        root = Path(directory)
        check_image = root / "buf-check.binpb"
        rpc_image = root / "pluginrpc.binpb"
        build_image(BUFPLUGIN, check_image, "buf.plugin.check.v1.CheckService")
        build_image(
            PLUGINRPC, rpc_image, "pluginrpc.v1.Spec", "pluginrpc.v1.Request",
            "pluginrpc.v1.Response",
        )

        (root / "Cargo.toml").write_text(
            '[package]\nname = "nexgen-buf-wire"\nversion = "0.0.0"\nedition = "2024"\n'
            '[dependencies]\nprost = "=0.14.6"\nprost-build = "=0.14.6"\nprost-types = "=0.14.6"\n'
        )
        (root / "src").mkdir()
        (root / "src/main.rs").write_text('''
use prost::Message;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    for path in std::env::args().skip(1) {
        let image = std::fs::read(path)?;
        let descriptors = prost_types::FileDescriptorSet::decode(image.as_slice())?;
        prost_build::Config::new()
            .out_dir(".")
            .enable_type_names()
            .disable_comments(["."])
            .compile_fds(descriptors)?;
    }
    Ok(())
}
''')
        subprocess.run(
            ["cargo", "run", "--quiet", "--", str(check_image), str(rpc_image)],
            cwd=root,
            check=True,
        )
        for filename in (
            "buf-check.binpb", "buf.plugin.check.v1.rs", "buf.plugin.descriptor.v1.rs",
            "buf.plugin.option.v1.rs", "pluginrpc.v1.rs",
        ):
            shutil.copyfile(root / filename, OUTPUT / filename)


if __name__ == "__main__":
    main()
