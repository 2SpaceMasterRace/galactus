# Walk normal and build dependency edges, including transitive ones.
def reachable($nodes; $pending; $seen):
  if ($pending | length) == 0 then
    $seen
  else
    $pending[0] as $id
    | if $seen[$id] then
        reachable($nodes; $pending[1:]; $seen)
      else
        [$nodes[$id].deps[]
          | select(any(.dep_kinds[]; .kind != "dev"))
          | .pkg] as $dependencies
        | reachable($nodes; $pending[1:] + $dependencies; $seen + {($id): true})
      end
  end;

(.packages | map(select(.name == "galactus-kernels" and .source == null))) as $kernels
| if ($kernels | length) != 1 then error("expected one Galactus kernel crate") else . end
| (.resolve.nodes | INDEX(.id)) as $nodes
| reachable($nodes; [$kernels[0].id]; {}) as $reachable
| [.packages[]
  | select($reachable[.id])
  | .name
  | select(test("^(pyo3($|-)|tokio($|-uring$)|async-std$|smol$|async-executor$|async-global-executor$|glommio$|monoio$)"))]
| unique
| if length == 0 then
    "Kernel dependency graph: no Python bindings or async runtimes"
  else
    error("kernel dependency graph contains: \(join(", "))")
  end
