"""The benchmark collector must leave a JSONL-only trace artifact for the UI."""
from pathlib import Path

from mtagentlens_benchmark.engine.collector_manager import CollectorManager
from mtagentlens_benchmark.workspace import BenchmarkWorkspace


def _manager(tmp_path: Path) -> CollectorManager:
    manager = CollectorManager(BenchmarkWorkspace.discover(Path("env")))
    manager._output_dir = tmp_path / "run" / "collector"
    manager._output_dir.mkdir(parents=True)
    return manager


def test_trace_log_artifact_keeps_only_json_event_objects(tmp_path):
    manager = _manager(tmp_path)
    (manager._output_dir / "collector.log").write_text(
        '{"source":"process","event":"EXEC","pid":1}\n'
        "Trace Monitoring\n"
        "Extracted binary to: /tmp/x\n"
        "{not-json\n"
        '{"source":"tls","event":"SSL_WRITE","pid":2}\n',
        encoding="utf-8",
    )
    manager._write_trace_log_artifact()
    content = (tmp_path / "run" / "trace.log").read_text(encoding="utf-8")
    assert content == (
        '{"source":"process","event":"EXEC","pid":1}\n'
        '{"source":"tls","event":"SSL_WRITE","pid":2}\n'
    )


def test_trace_log_artifact_is_not_written_when_no_events_exist(tmp_path):
    manager = _manager(tmp_path)
    (manager._output_dir / "collector.log").write_text(
        "Trace Monitoring\nonly human log lines\n", encoding="utf-8"
    )
    manager._write_trace_log_artifact()
    assert not (tmp_path / "run" / "trace.log").exists()
