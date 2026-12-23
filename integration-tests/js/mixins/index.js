// Runtime for tests/fixtures/mixins.d.ts: a mixin is no class, and its
// members are installed on the prototype of each class that includes it,
// as a host installs a WebIDL mixin's.
const include = (target, ...mixins) => {
  for (const mixin of mixins) {
    Object.defineProperties(target.prototype, Object.getOwnPropertyDescriptors(mixin));
  }
};

const Clickable = {
  click(times = 1) {
    if (times < 0) throw new RangeError("a click can't be undone");
    this.clicked = (this.clicked ?? 0) + times;
    this.onclick?.(this.clicked);
    return this.clicked;
  },
  onclick: null,
  on(event, times) {
    return times === undefined ? `on:${event}` : `on:${event}:${times}`;
  },
};

const Labelled = {
  describe() {
    return `${this.constructor.name}:${this.label}`;
  },
  relabel(label) {
    this.label = label;
    return this;
  },
};

const Titled = {
  get title() {
    return `title:${this.label}`;
  },
};

const Hoverable = {
  describe() {
    return `hovered:${this.constructor.name}`;
  },
  hover() {
    return true;
  },
};

export class Widget {
  constructor(id) {
    this.id = id;
  }
}

export class Button extends Widget {
  constructor(id) {
    super(id);
    this.label = id;
  }
}
include(Button, Clickable, Labelled, Titled);

export class Link extends Widget {
  constructor(href) {
    super(href);
    this.href = href;
    this.label = 0;
  }
}
include(Link, Clickable, Labelled);
Link.prototype.describe = function () {
  return `link:${this.href}`;
};

export class Toggle extends Widget {
  get checked() {
    return (this.clicked ?? 0) % 2 === 1;
  }
}
include(Toggle, Clickable);

export class Surface {
  label = "surface";
}
include(Surface, Clickable, Labelled);

export class IconButton extends Button {
  constructor(id, icon) {
    super(id);
    this.icon = icon;
  }
}
include(IconButton, Hoverable);

export class Chip extends Widget {
  constructor(id) {
    super(id);
    this.label = id;
  }
}
// `describe` is the first's, as the last mixin installed is the one read.
include(Chip, Hoverable, Labelled);

export class ClickError extends RangeError {
  constructor(clicks) {
    super(`${clicks} clicks`);
    this.clicks = clicks;
  }
}

export const clicks = (target) => target.clicked ?? 0;
