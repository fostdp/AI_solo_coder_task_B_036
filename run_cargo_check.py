# -*- coding: utf-8 -*-
import subprocess
import os

os.chdir(r"d:\SOLO-2\AI_solo_coder_task_B_036\backend")

result = subprocess.run(
    ["cargo", "check"],
    capture_output=True,
    text=True,
    timeout=300
)

print("STDOUT:")
print(result.stdout)
print("\nSTDERR:")
print(result.stderr)
print(f"\nReturn code: {result.returncode}")

with open(r"d:\SOLO-2\AI_solo_coder_task_B_036\cargo_errors.txt", "w", encoding="utf-8") as f:
    f.write("STDOUT:\n")
    f.write(result.stdout)
    f.write("\nSTDERR:\n")
    f.write(result.stderr)
