# -*- coding: utf-8 -*-
import subprocess
import os
import sys

os.chdir(r"d:\SOLO-2\AI_solo_coder_task_B_036\backend")

print("Starting cargo check...")
sys.stdout.flush()

try:
    result = subprocess.run(
        ["cargo", "check"],
        capture_output=True,
        text=True,
        timeout=600
    )
    
    output_file = r"d:\SOLO-2\AI_solo_coder_task_B_036\cargo_check_result.txt"
    with open(output_file, "w", encoding="utf-8") as f:
        f.write("=== STDOUT ===\n")
        f.write(result.stdout)
        f.write("\n=== STDERR ===\n")
        f.write(result.stderr)
        f.write(f"\n=== Return code: {result.returncode} ===\n")
    
    print(f"Output saved to {output_file}")
    print(f"Return code: {result.returncode}")
    
    if result.stderr:
        print("\n=== Last 50 lines of stderr ===")
        lines = result.stderr.strip().split('\n')
        for line in lines[-50:]:
            print(line)
            
except subprocess.TimeoutExpired:
    print("cargo check timed out after 600 seconds")
except Exception as e:
    print(f"Error: {e}")
