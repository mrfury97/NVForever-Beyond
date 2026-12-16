"""`python tools/smoke/main_run.py ...`: every scenario against main's head (smoke/mainrun.py, #7892)."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from smoke.mainrun import main  # noqa: E402

sys.exit(main())
