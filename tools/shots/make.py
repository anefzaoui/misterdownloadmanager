import pathlib
p = pathlib.Path("target/shots/raw")
p.mkdir(parents=True, exist_ok=True)
(p / "none.txt").write_text("none")
