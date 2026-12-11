pub struct Lists {
    pub start: Vec<i32>,
    pub targets: Vec<i32>,
}

impl Default for Lists {
    fn default() -> Self {
        Lists {
            start: vec![0],
            targets: Vec::new(),
        }
    }
}

impl Lists {
    pub fn of(&self, at: i32) -> &[i32] {
        let Ok(at) = usize::try_from(at) else {
            return &[];
        };
        let from = self.start.get(at).copied().unwrap_or(0) as usize;
        let to = self.start.get(at + 1).copied().unwrap_or(0) as usize;
        self.targets.get(from..to).unwrap_or(&[])
    }

    pub fn count(&self) -> usize {
        self.start.len().saturating_sub(1)
    }
}

// No recursion, as a walk can be deeper than the call stack allows. Each
// component comes after every component it reaches.
pub fn for_each_strongly_connected(edges: &Lists, visit: &mut dyn FnMut(&mut Vec<i32>)) {
    let size = edges.count();
    let mut order = vec![-1i32; size];
    let mut low = vec![0i32; size];
    let mut open = vec![false; size];
    let mut stack: Vec<i32> = Vec::new();
    let mut path: Vec<i32> = Vec::new();
    let mut next_edge: Vec<i32> = Vec::new();
    let mut visited = 0;
    let enter = |node: i32,
                 order: &mut Vec<i32>,
                 low: &mut Vec<i32>,
                 open: &mut Vec<bool>,
                 stack: &mut Vec<i32>,
                 path: &mut Vec<i32>,
                 next_edge: &mut Vec<i32>,
                 visited: &mut i32| {
        order[node as usize] = *visited;
        low[node as usize] = *visited;
        *visited += 1;
        stack.push(node);
        open[node as usize] = true;
        path.push(node);
        next_edge.push(edges.start[node as usize]);
    };
    let mut members = Vec::new();
    for root in 0..size as i32 {
        if order[root as usize] != -1 {
            continue;
        }
        enter(
            root,
            &mut order,
            &mut low,
            &mut open,
            &mut stack,
            &mut path,
            &mut next_edge,
            &mut visited,
        );
        while let Some(&node) = path.last() {
            let depth = path.len() - 1;
            let edge = next_edge[depth];
            if edge < edges.start[node as usize + 1] {
                next_edge[depth] = edge + 1;
                let target = edges.targets[edge as usize];
                if order[target as usize] == -1 {
                    enter(
                        target,
                        &mut order,
                        &mut low,
                        &mut open,
                        &mut stack,
                        &mut path,
                        &mut next_edge,
                        &mut visited,
                    );
                } else if open[target as usize] {
                    low[node as usize] = low[node as usize].min(order[target as usize]);
                }
                continue;
            }
            path.pop();
            next_edge.pop();
            if let Some(&parent) = path.last() {
                low[parent as usize] = low[parent as usize].min(low[node as usize]);
            }
            if low[node as usize] == order[node as usize] {
                members.clear();
                loop {
                    let member = stack.pop().unwrap_or(node);
                    open[member as usize] = false;
                    members.push(member);
                    if member == node {
                        break;
                    }
                }
                members.sort_unstable();
                visit(&mut members);
            }
        }
    }
}
