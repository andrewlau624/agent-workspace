// Test and step recordings of a session (the adoption spec under docs/audit, WS3). Placeholder shapes for the coming backend.
export interface TestStep {
  id: string;
  title: string;
  state: "pending" | "running" | "passed" | "failed";
  /** Offset into the recording. */
  at_ms: number;
  frame_path: string | null;
}
export interface Recording {
  id: string;
  session_id: string;
  title: string;
  started_at: string;
  duration_ms: number | null;
  steps: TestStep[];
}
