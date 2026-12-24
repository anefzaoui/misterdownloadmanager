import pathlib
pathlib.Path("target/shots/raw").mkdir(parents=True, exist_ok=True)
pathlib.Path("target/shots/raw/none.txt").write_text("not in this run")
