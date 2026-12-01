@echo off
REM Builds dist\revit2print\revit2print.exe (folder build, no Python needed on target PC).
REM Must be run ON Windows: PyInstaller cannot cross-compile from Linux.
cd /d "%~dp0"
if not exist .venv ( py -3 -m venv .venv )
.venv\Scripts\python -m pip install -r requirements.txt pyinstaller
.venv\Scripts\pyinstaller --noconfirm --windowed --name revit2print ^
  --collect-all trimesh --collect-all embreex --collect-all shapely --collect-all mapbox_earcut ^
  --hidden-import scipy.sparse.csgraph._validation ^
  revit2print_gui.py
echo.
echo Done: dist\revit2print\revit2print.exe
pause
