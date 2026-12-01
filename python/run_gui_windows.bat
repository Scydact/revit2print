@echo off
REM One-click launcher: creates a local venv on first run, then opens the GUI.
cd /d "%~dp0"
if not exist .venv (
  py -3 -m venv .venv || (echo Install Python 3.10+ from python.org first & pause & exit /b 1)
  .venv\Scripts\python -m pip install --upgrade pip
  .venv\Scripts\python -m pip install -r requirements.txt
)
start "" .venv\Scripts\pythonw revit2print_gui.py
