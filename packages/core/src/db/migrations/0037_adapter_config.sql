-- How to call the project's adapter entry, read from `.flywheel/adapter.json` (issue #2119). The
-- landing and lane commands the file names are written to `landing_command` and `lane_command`.
-- NULL: the project has no adapter file.
ALTER TABLE projects ADD COLUMN adapter_entry TEXT CHECK (adapter_entry IS NULL OR length(adapter_entry) > 0);
