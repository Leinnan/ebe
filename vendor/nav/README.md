# nav for Ebe

Pure CPU-only pathfinding and local crowd avoidance with zero dependencies beyond `core` —
runs identically on dedicated servers, headless tests, desktop, mobile, and browsers.

- **`NavGrid`**: weighted 2D grid A* with diagonal/corner-cutting controls and supercover
  line-of-sight path smoothing.
- **`NavMesh`**: convex polygonal navigation mesh with automatic shared-edge portal linking,
  polygon-graph A*, and the **Simple Stupid Funnel Algorithm** for exact shortest paths.
- **`step_avoidance`**: lightweight reciprocal velocity obstacle (RVO) local crowd
  avoidance so agents steer smoothly past one another without overlapping.
