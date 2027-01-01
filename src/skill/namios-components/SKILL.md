---
name: namios-components
description: Write a component for namiOS, an item in the bar with a panel, a widget on the desktop or a page in Settings. Use it when someone wants their own information or controls in namiOS's bar, on its desktop or in Settings.
---

# Components for namiOS

A component is a folder with a `component.nami`, in nami's language, inside a package that installs it. It says which data there is and what is shown of it. namiOS fetches the data, keeps it up to date and draws the view. There is no colour, font, size or layout to set. Loading and errors are drawn by namiOS too.

## The loop

1. `nami component new "Next departures"` makes a package, in `packages/` of the git repository you are in if it has that folder, else here. Add `--widget` for the desktop in place of the bar.

   ```
   next-departures/package.nami          installs the component; write its sentence on the first line
   next-departures/component/component.nami    the component
   next-departures/component/functions/     your own functions, if any
   next-departures/component/test/          recorded data
   ```

2. Write `component.nami`, and `test/fetch.json` or `test/run.json` if it gets data.
3. `nami component check next-departures` reads it, runs it everywhere it shows and uses every control once. An error has the line and what to write there. Fix until it passes.
4. `nami component preview next-departures --screenshot out.png` draws the widget if it has one, else the bar with its panel, else the page in Settings. `--place bar`, `dock`, `screen`, `widget` or `settings` picks one. Look at each place it has. `--both` makes `out-light.png` and `out-dark.png`. `--event "Title=value"` uses a control first (again for another; for a button or row, `--event "Title"`; for one in a `for`, `--event "Item > Title"`). It also prints the view and the state as text. `--json` prints its places and access in place of the view.
5. Look at the picture. Is the first thing the most useful one? Is something said twice? Fix, and go back to 3.
6. When they want to see it on their desktop: `nami desktop use next-departures`. It links the component, turns it on, and follows each save. It may print the access the component asks for: allowing it is the person's, in Settings › Desktop. `--off` takes it away again.

To let them see it before it is turned on, and to propose a style or another look, use `nami desktop preview` (see On their desktop, before it is changed).

`check` asks no host, and runs the component's own programs only against stand-ins. `preview` runs none of them. Both use the recorded answers (see Test data).

## An example

```
from std import {
	list
	time
}
from net import fetch

component "Next departures" {
	about "Departures from one stop."
	places {
		bar
		settings
	}
	every "60s"
	state {
		stop "9001"
	}
	data {
		reply fetch.json "https://api.example.com/v1/departures?stop={stop}" {
			departures list {
				line text
				destination text
				at time
				platform text optional
			}
		}
		now time.now
		ahead list.from reply.departures at now
		soon list.first ahead 8
		next list.item soon 1
		wait time.until next.at
	}
	view {
		section {
			for d in soon {
				data {
					left time.until d.at
				}
				row "{d.line} {d.destination}" left {
					detail d.platform
				}
				empty "No departures in the next hour."
			}
		}
		section {
			choice "Stop" stop {
				options {
					"9001" "Central"
					"9002" "Harbour"
				}
			}
		}
	}
	bar {
		icon "clock"
		text "{next.line} {wait}"
	}
}
```

- One thing to a line: a name, then its values, then maybe a block `{ }`. Quotes around text, none around names and numbers. Indent with tabs. `//` starts a comment.
- `places`: `bar` is an item in the bar, whose panel shows the view. `control-center` opens the view where Control Center would, from its icon in the bar and its shortcut. `control-center-tile` is a tile in Control Center. `dock` stands in place of the Dock. `screen` stands anywhere on the screen, or in place of the bar. `widget` is a widget on the desktop. `settings` is a page in Settings with the view. `island` is the clock in the middle of the bar, which expands while something is going on. `launcher` is results in Search. One or more of them. A component with only a Dock, a part on the screen, a widget, the island or the launcher needs no `view`.
- `every`: how often the data is read again, from `"30s"` to a day. `"60s"` if not said. Nothing runs between two readings while the view is closed. A widget covered by windows isn't read.

## state

What can change: a name and a plain value to a line. `stop "9001"`, `minutes 25`, `loud true`, or `ends none` for "nothing yet". A control or a `set` changes it, and it is remembered.

## data

What is worked out: from `state`, from other lines, or from outside. It can't be `set`. Each line has a name and one of these:

- **One function's answer**: `soon list.first ahead 8`. The function is followed by its arguments, with no parentheses or commas. It is worked out again when something it uses changes.
- **A text of others**: `label "{stop}, {count}"`.

A call can't be inside another call, and there are no operators. Give each step a line and a name:

```
used math.multiply hours rate
total math.round used 2
```

A view is worked out from `state` and `data` and nothing else: it reads their lines and calls no function. The order of lines doesn't matter. A name has small letters, digits and `-`. `next.at` is a field of a block. In a text, only a name goes in `{ }`: `"{next.line}"`. `{{` is a brace.

A missing value (an optional field, `none`, an item that isn't there) makes what is worked out from it missing. A row, text or detail of a missing value isn't shown.

**A field as an argument**: some functions take a field's name, such as `at` in `list.sort departures at`. That is always the field of the list's items. No line in `state` or `data` can have the same name.

**Shapes**: `fetch.json` has a block with the answer's shape. Name only the fields you use: `text`, `number`, `yes-no`, `time`, `duration` (seconds), `bytes`, `{ ... }` for a block, `list` or `map` before one of them, and `optional` after one that can be missing (for a block: `user optional { ... }`). Names are as in the answer, capitals too. For an answer that is a list itself: `fetch.json "https://..." list { ... }`. A `time` is read from ISO dates and Unix seconds. A map is asked with `map.get rates "EUR"`.

**The item with the smallest value**, all of it: `list.sort` by the field, then `list.item sorted 1`. An item without the field is left out by the functions that take one. `list.fill` gives it another field's value first.

**Shown by itself**: a time as `14:05`, a duration as `8 min`, bytes as `1.2 GB`. Keep a time a `time` and don't make text of it.

**Durations** are written `"25m"`, with s, m, h, d or w. For a number that a slider sets, `time.minutes minutes` makes one.

## Functions

Import the module, then call `module.function`. Import only what you use: check stops at an unused one.

`from std import`: these only compute.

```
list.count list: how many items
list.field list field: that field of each item, as a list
list.fill list field other: the list, with other's value where field is missing
list.first list 8: the first 8 items
list.from list field value: the items whose field is the value or more, or later
list.item list 1: the first item
list.last list 8: the last 8 items
list.max list field: the largest
list.min list field: the smallest
list.move list a b: the list with its item a where b is
list.order list field values: the items in the order their field has in the values, the others after them
list.rows block: a block of lists of the same length, as a list of items with those fields
list.sort list field: the smallest or earliest first
list.sort-down list field: the largest or latest first
list.sum list field: all of them added
list.until list field value: the items whose field is less than the value, or earlier
list.where list field value: the items whose field is the value
list.without list field value: the items whose field isn't the value
logic.and a b: whether both are true
logic.choose yes-no a b: a when it's true, else b
logic.equal a b: whether they're the same
logic.greater a b: whether a is more than b, or later
logic.less a b: whether a is less than b, or earlier
logic.not a: the opposite
logic.or a b: whether one of them is true
map.get map key: the map's value for that key
math.add a b
math.divide a b: missing when b is 0
math.multiply a b
math.round a 2: with at most 2 decimals
math.subtract a b: a without b
text.contains text part: whether the part is in it, in any case
text.number text: the number it's written as, or missing
text.split text ",": the parts as a list
time.after "25m": the time 25 minutes from now. For a number of minutes in state, time.minutes makes it a duration first
time.day time: Mon
time.in-minutes duration: how many minutes it is, as a number
time.minutes 25: a number of minutes as a duration
time.now: the time now
time.since time: how long ago
time.today: midnight, as today began
time.until time: how long until then
```

`from net import`: these ask other computers.

```
fetch.image "https://host/{name}.jpg": the picture at an address, for image.show
fetch.json "https://host/path?q={name}" { shape }: what the address answers, as JSON
fetch.text "https://host/path": what the address answers, as text
```

`from desktop import`: these do something on the computer. What else `desktop` has is under The desktop.

```
answer.send value: what nami desktop show prints, only in a click there
clipboard.copy text: the text on the clipboard, only in a click
link.open "https://host/page": the page in the browser, only in a click
notifications.send "Title" "Text": a notification
```

An address starts with `https://` and a host, written out. Values in `{ }` after that are encoded, `/` too: for `ada/engine` as two parts of a path, use two values. It isn't asked while one of them is missing or `""`. The person is asked to allow each host. There are no headers or keys.

If what you need isn't here, write a function of your own (see Your own functions).

## view

| Element | |
|---|---|
| `section "Title" { ... }` | Elements in it. The title is optional. `note "..."`: one quiet line under it. Not in another section. |
| `row "Title" value { ... }` | The value is optional. `detail`, `icon`, `click { }` |
| `switch "Title" name { ... }` | A yes-no. `detail`, `change { }` |
| `choice "Title" name { ... }` | `options { }`: `"value" "Label"` to a line, or the value alone. Or `options name`, a list of texts. `detail`, `change { }` |
| `button "Label" { ... }` | `click { }` is needed. `title` and `detail` stand beside it. `main true` for the one thing the view is for. |
| `text "Words"` | Quiet words. With `{ headline true }`, one large value. |
| `text-field "Title" name { ... }` | `placeholder`, `detail`, `change { }`. A field for a number gives a number. It is used when the typing pauses, or on Enter. |
| `slider "Title" name { ... }` | `min`, `max`, `step`, `unit`, `detail`, `change { }` |
| `progress "Title" value { ... }` | `max` (100), `detail` at its right |
| `chart "Title" list { ... }` | `x` and `y`: fields of its items. `kind line` or `bars`. `unit` |

A control with a value of `state` changes it by itself. `change` is for when more happens. With any other value, such as `d.muted` of a list's item, it is needed:

```
switch "Muted" d.muted {
	change {
		audio.set-muted d.id value
	}
}
```

In `change`, `value` is the new value.

```
if ends { ... }
else { ... }
```

`else` is on its own line. `if` takes one name. No is: false, missing, `""` and an empty list. For a comparison, make a line in `data`: `late logic.greater wait 10`.

`for d in soon { ... }` shows its elements for each item. It can have a `data { }` of its own for what is worked out from the item. `empty "..."` in it is shown when the list has nothing.

### Layout

With `from ui import layout`, a view places its elements itself:

| | |
|---|---|
| `layout.columns { ... }` | side by side, equally wide; a button is as wide as its label |
| `layout.stack { ... }` | under each other, as one part of a `columns` or `grid` |
| `layout.grid 3 { ... }` | in rows of 3 (2 to 6) |
| `layout.layers { ... }` | on top of each other, centered; the first is the lowest |
| `layout.circle 140 { from 180 and to 270 ... }` | on a circle of that radius. `from` and `to` are degrees from the top, clockwise; without them it is the whole circle. Its center is the circle's, also with a part of it. `item 50` is about how large one element is |

```
layout.columns {
	layout.stack {
		text "{song.title}" {
			headline true
		}
		text song.artist
	}
	button "Play" {
		click {
			player.play song.id
		}
	}
}
```

They hold any element but `section`, with `if` and `for`, and each other, 4 deep. A section can hold them. Words and buttons in one stand free; rows, controls and charts get a card. A panel is 340 pixels wide, so two or three columns fit. They're for `view`, not for a widget or the launcher.

### Pictures

`from ui import image`, then in a view:

```
image.show "images/cover.png" {
	about "The cover of Kind of Blue"
	size small
}
```

- The file is in the component's folder: PNG, JPEG or WebP, at most 8 MB.
- A picture at an address is a line in `data`, and the view has its name: `cover fetch.image "https://covers.example.com/{id}.jpg"`, then `image.show cover`. The host is written in it as in `fetch.json`, and counts among the hosts the component asks. For each item of a list, the line goes in the `data` block of its `for`:

  ```
  for album in albums {
  	data {
  		cover fetch.image "https://covers.example.com/{album.id}.jpg"
  	}
  	image.show cover {
  		about album.title
  	}
  }
  ```

- `about` is what a screen reader says.
- `size small` is 56 pixels square, `medium` 112. Without it the picture is as wide as its place.
- It's for `view`, 48 at most. `preview` shows a picture at an address only with `--live`.

What a click does, in `click`, `change` and `at`, is steps from top to bottom:

- `set name value`, or with one call: `set ends time.after "25m"`. Every step reads the values from before the click.
- A call that does something: `notifications.send "Title" "Text"`, or your own function.
- `if name { ... }`

### Shapes

With `from ui import shape`, a view is drawn at sizes and in colors written in the file:

| | Fields |
|---|---|
| `shape.box { ... }` | `width`, `height`, `padding`, `gap`, `radius`, `fill`, `border`, `opacity`, `direction` (`row`, `column`), `align` (`start`, `center`, `end`), `justify` (`start`, `center`, `end`, `between`), `fill-end` and `fill-angle` (a gradient from `fill`), `press-fill` (under the pointer), `grow` (1.3: it grows that much under the pointer, over what is beside it; needs `width`, `height` and `click`), `about`, `click`. Everything else in it is an element, `shadow` (`soft`, `deep`), `max-width`, `max-height`, `scroll` (`down`, `across`: what is longer than the box scrolls in it), `wrap true` (a row goes on in the next line), `clip true` (nothing is drawn outside its rectangle; give what is in it the same `radius`), `stretch true` (it takes the room left beside the others) |
| `shape.text "..." { ... }` | `size`, `weight` (`normal`, `medium`, `semibold`, `bold`), `color`, `font` (`sans`, `mono`), `opacity`, `align`, `max-width` (one line, cut with … where it is longer: for what comes from outside, such as a title) |
| `shape.icon "moon" { ... }` | `size`, `color`, `turn` (degrees), `spin` |
| `shape.image app.icon { ... }` | `size` or `width` and `height`, `radius`, `opacity`, `about` |
| `shape.ring value { ... }` | `max`, `size`, `thickness`, `color`, `ground`, `from`, `to` (degrees, for a part of a ring), `spin`, `about` |
| `shape.line values { ... }` | a line through a list of numbers: `width`, `height`, `color`, `fill` (under it), `thickness`, `least` and `most` (the bottom and the top; without them the smallest and the largest value), `opacity` |
| `shape.path "M 0 20 Q 40 0 80 20" { ... }` | any form, as the `d` of an SVG path, in points: `width`, `height`, `color` (along it), `fill` (in it), `thickness`, `turn`, `spin`, `opacity`. A `{name}` in the text puts a value in it |

Each also has `x` and `y`: moved that far to the right and down, over what is beside it.

`spin 6` is a turn in 6 seconds; below 0 it is counterclockwise. It draws all the time, which costs power: put it in an `if`, for while something runs. A ring goes to a new value by itself. With Reduce Motion on, nothing turns.

Text has `weight light` too, for large sizes. A color can be see-through: `"#ffffff30"`, the last two digits from `00` to `ff`.

```
shape.box {
	direction row
	gap 10
	padding 10
	radius 20
	fill surface
	for app in apps {
		shape.box {
			about app.name
			shape.image app.icon {
				size 48
			}
			click {
				dock.open app.id
			}
		}
	}
}
```

- A color is `surface`, `text`, `muted`, `accent`, `on-accent` (what is written on it), `panel`, `ground`, `soft` (a quiet fill), `line`, `white`, `black`, `red`, `orange`, `green`, `blue`, or `"#3d9270"`. `surface` is what namiOS's own panels are made of, for the outermost box. `surface`, `text`, `muted`, `accent`, `panel`, `ground` and `line` have one value in the light look and one in the dark.
- Sizes are in pixels. A field can be a value in data: `width bar.length`.
- `about` is what a screen reader says. A box with `click` needs it.
- Use `row`, `switch` and the other elements where they fit: they have the look, the focus and the keys already.
- It's for `view`, `dock` and `screen`, not for a widget or the launcher. Boxes go 10 deep.

A field can be in an `if`, over the one before it:

```nami
shape.box {
	fill panel
	if app.focused {
		fill accent
	}
	shape.text app.name
}
```

### Motion

`from ui import motion`. In any shape's block:

| Field | What it does |
|---|---|
| `motion.change smooth` | a new width, color, opacity or place is moved to, not jumped to. `quick` is faster, `bouncy` goes a little past it |
| `motion.enter up` | how it comes when it is new in the view: `fade`, `scale`, or from a side: `up`, `down`, `left`, `right` |
| `motion.leave fade` | how it goes when it is no longer in the view |
| `motion.delay 0.05` | seconds before it comes, for one after another |

In a `for`, an item keeps its identity by its field `id`, `key`, `name` or `title`, so a list in a new order moves to it. Nothing moves with Reduce Motion on. Use it where something changes because of the person; what changes by itself every second stays still.

### Input

`from ui import input`. In a `shape.box`, beside `click`:

| Block | When, and what `input` has in its steps |
|---|---|
| `input.hover { ... }` | the pointer comes onto it or leaves: `input.on` |
| `input.scroll { ... }` | `input.dx`, `input.dy`: how far; down and right are more than 0 |
| `input.drag { ... }` | `input.dx`, `input.dy` from where it was pressed; `input.across`, `input.down`, `input.up`: where in the box, 0 to 100, from its left, its top and its bottom; `input.done`: let go |
| `input.carry item.id` | a field: the box can be picked up, and carries this text |
| `input.over { ... }` | something carried comes onto this box: `input.item` is what it carries |
| `input.drop { ... }` | it is let go on this box: `input.item` |
| `input.menu { input.choice "Close" { ... } }` | a menu on a right click. `input.line` is a line in it; `if` and `for` work |
| `input.key "escape" { ... }` | a key, while the component has the keyboard: a letter, a digit, `escape`, `enter`, `space`, `tab`, `up`, `down`, `left`, `right`, `home`, `end`, `delete`, `backspace` |

namiOS draws what is dragged under the pointer. A list the person puts in their own order:

```nami
shape.box {
	direction row
	for name in order {
		shape.box {
			about name
			input.carry name
			input.over {
				set order list.move order input.item name
			}
			motion.change smooth
			shape.text name
		}
	}
}
```

A widget has `click` only. A drag, a scroll or a menu is never the only way to do something.

### Parts

What is drawn more than once is a `part`: lines with a name, and the values they take. It stands above `component`:

```nami
part meter name amount {
	shape.box {
		gap 4
		shape.text name {
			size 11
			color muted
		}
		shape.ring amount
	}
}
```

`meter "Sound" volume` draws it. The last value can be a block, `key "Mute" { sound.mute true }`, which goes where the part writes its name: as elements, or as steps in a `click`. A part sees only what it is given. Parts for several components go in a file `parts.nami` in a folder: `from ./parts import kit` reads parts/kit/parts.nami, and `kit.meter` is one of its parts.

## Design

For what is drawn with `shape`. The place and the form are free. These are not, unless the person asks for something else:

1. **One purpose.** It shows one thing, or a few that are used together. Leave out what nobody asked for.
2. **Surfaces.** The outermost box is `fill surface`. No gradients, no glow, no box in a box in a box.
3. **Color.** `text` and `muted` for words and symbols, `accent` for what is on or picked, `red` for what is wrong. App icons, covers and pictures bring the other colors.
4. **Hierarchy.** Three text sizes at most: one large, one for text (13 or 14), one for details (11 or 12). Size and weight show what matters, not color.
5. **Spacing.** Multiples of 4. The same distance to each edge of the screen: 8 or 12. As much room inside a box on each side.
6. **Corners.** The radius inside is the radius outside less the padding: 24 with `padding 12` holds 12. A pill's radius is half its height.
7. **Meaning.** A ring or a number has a symbol or a name beside it.
8. **Motion.** An answer to the pointer or to a change. Nothing moves by itself.
9. **Both looks.** It is right in light and dark: look at `preview --both`.
10. **Room to press.** 24 px at least. What is drawn in it can be smaller.

`nami component check` says `design:` for what it can see of these. Fix it, or know why not.

## bar

`icon` and `text`, under 12 characters. `countdown ends` in place of `text` shows what is left until a time, second by second. `if` and `else` work here, around `icon` too: with nothing to show, the item is hidden. A press opens the panel with `view`. With `click { ... }` in the bar a press does those steps instead, and the component has no `view`; it needs a function with `watch` in `data`, so that it is running when it is pressed. What happens at the time is beside `view`:

```
at ends {
	notifications.send "Focus" "The break is over."
	set ends none
}
```

Icons: apple, at-sign, battery, bell, bluetooth, calculator, calendar, camera, car, check, clipboard, clock, cloud, cloud-sun, code, compass, computer, contrast, cpu, disk, download, eye, file, flag, folder, gamepad, headphones, heart, history, home, image, info, keyboard, leaf, lightbulb, location, lock, log-out, memory, mic, moon, mouse, music, nearby, network, package, pause, people, phone, play, plug, power, printer, privacy, rain, restart, search, server, settings, smile, snow, speaker, star, sticky-note, stop, storm, sun, sync, terminal, text, trash, trophy, unlock, updates, video, volume, wifi, window, zap.

## island

For something going on now: a recording, a timer, a build. The clock expands and shows it until the block has nothing to show.

```nami
from ./functions import dictation

component "Dictation" {
	about "Shows that dictation is listening, beside the clock."
	places {
		island
	}
	data {
		now dictation.state
	}
	island {
		if now.listening {
			icon "mic"
			text "Listening"
			elapsed now.since
			click {
				dictation.stop
			}
			button "Cancel" {
				icon "stop"
				click {
					dictation.cancel
				}
			}
		}
	}
}
```

- It has `icon`, `text`, `countdown` (time left until a time) or `elapsed` (time since one), `click`, at most 2 `button`s at a time, and `if` and `else`.
- With `countdown` or `elapsed`, the clock's right side shows the time, and `text` appears when the pointer is on it. namiOS counts the seconds.
- `click` runs when the island is pressed. Without it, a press opens the island's card.
- A `button` shows its icon, or its title when it has none. A screen reader says the title.
- The component starts when a program runs `nami-desktop island show <component>`, `<component>` being its folder's name. Run it again when something has changed: the component then reads its data from outside again. It ends by itself when the block has nothing to show. Nothing runs in between.
- `preview` does not draw the island. `nami component check` reads the block and runs it with the test data.

## launcher

Results in Search, below apps and files. The component runs while Search is open.

```nami
from std import list
from desktop import clipboard
from ./functions import emoji

component "Emoji" {
	about "Find an emoji by name and copy it."
	places {
		launcher
	}
	state {
		phrase ""
	}
	data {
		found emoji.search phrase
	}
	launcher {
		query phrase
		for e in found {
			row e.name {
				icon "smile"
				detail e.symbol
				click {
					clipboard.copy e.symbol
				}
			}
		}
	}
}
```

- `query` names a text in `state`. What is typed is set there, and the lines that use it are computed again.
- The block has only `row`, `for`, `if` and `else`. A `row` without `click` can be read and copied, not selected.
- Search shows 3 results of one component and 5 of all components together. Rows that are not there within 200 ms of the last letter are shown when they come.
- The person allows it once: a component with a `launcher` reads what is typed in Search. One in a package of `system.nami` that has no network, commands or files is not asked about.
- While it computes one query, only the newest of the ones typed since is sent after it.

## dock

With `places { dock }` the component stands in place of namiOS's Dock, on every screen, at the edge and with the `on` of `namios dock`. Its `dock` block draws all of it: there is no panel, ground or edge that isn't in the file.

```
dock {
	shape.box {
		direction row
		gap 10
		padding 8
		radius 22
		fill panel
		for app in apps {
			shape.box {
				about app.name
				shape.image app.icon {
					size 48
				}
				click {
					dock.open app.id
				}
			}
		}
	}
}
```

- `apps dock.apps` in `data`, with `from desktop import dock`.
- Its height is what is kept free of windows, 320 pixels at most.
- It never has the keyboard, so it has no `text-field` and no `choice`.
- namiOS's Dock is shown until the person allows the component's access, and again if the component stops. With several on, the first one stands.
- `if app.windows` is true for 0 too: a number is there. Use `app.open`.

`at`, `x`, `y` and `layer` in it, as in `screen`, put it somewhere else than at the edge. Then no room is kept free for it.

## screen

With `places { screen }` the `screen` block is drawn on a surface of its own on every screen.

```
screen {
	at bottom-right
	x -40
	y -40
	shape.ring load {
		size 120
	}
}
```

| | |
|---|---|
| `at` | `top-left`, `top`, `top-right`, `left`, `center`, `right`, `bottom-left`, `bottom`, `bottom-right`. `center` if not said |
| `x`, `y` | pixels from there, to the right and down. At the top, 0 is right below the bar. It can go past the edge |
| `layer` | `desktop`, under the windows, if not said; `top`, over them |
| `reserve true` | windows are kept clear of it. For `at` `top`, `bottom`, `left` or `right` |
| `stretch true` | it is as long as the edge: the outer box fills it, with its parts at both ends with `justify between` |
| `replaces bar` | it stands in place of namiOS's bar |
| `replaces notifications` | it draws notifications as they arrive, in place of namiOS's banners |
| `replaces search` | it draws Search (`Super+Space`) while it is open |
| `replaces switcher` | it draws the window switcher (`Super+Tab`) while it is open |
| `replaces all-apps` | it draws All Apps while it is open |
| `replaces calendar` | it draws the calendar that opens from the bar's clock |
| `replaces island` | it draws the Island, in the middle of the bar |
| `replaces level` | it draws the level after a volume or brightness key |
| `replaces network`, `replaces sound`, `replaces battery`, `replaces do-not-disturb` | it draws the panel that item of the bar opens |
| `replaces clipboard` | it draws the clipboard history (`Super+V`) while it is open |
| `replaces power` | it draws the power menu while it is open |
| `replaces shortcuts` | it draws the list of keyboard shortcuts while it is open |
| `replaces emoji` | it draws the emoji picker while it is open |
| `replaces lock-screen` | it draws the lock screen, but for the password field |
| `password` | with `replaces lock-screen`: where the password field is, a place as in `at`. `bottom` if not said |

- A press beside what is drawn goes to what is under it: a box with `fill`, `click` or something from `input` takes the pointer. An empty one at the edge with `input.hover` is how something slides out from there.
- It has no `text-field` and no `choice`. It has the keyboard for `input.key` only, after a press on it.
- One in place of the bar is where the person finds the time, the network and the sound: show them, or say that it doesn't.

### Notifications

`replaces notifications` needs `notifications.new` in `data`: those shown now, newest first, 4 at most. The surface is on the screen in use, over every window, and empty while there are none.

```
data {
	new notifications.new
}
screen {
	at top-right
	x -12
	y 12
	replaces notifications
	for n in new {
		...
	}
}
```

- Give `n.title` and `n.text` a `max-width`: they can be long. Show them and each of `n.buttons`, with `notifications.press n.id b.key` in the button's `click`. `notifications.open n.id` is for a press on the rest.
- namiOS receives them, takes each away after the time set in Settings (not while the pointer is over them), and keeps them in the list (`Super+N`). Do Not Disturb holds them back.
- `n.urgent` ones stay until they are pressed or dismissed: give them `notifications.dismiss n.id`.
- namiOS's banners are shown until the person allows the component's access, and again if it stops.

### Search

`replaces search` needs `search.results` in `data`. namiOS opens it, has the keyboard, finds the results and opens the selected one with Return. The component draws `search.text` and the results.

```
data {
	typed search.text
	found search.results
}
screen {
	at center
	replaces search
	...
}
```

- Draw every result: the arrow keys go through all of them, 12 at most. The one with `r.selected` has to stand out. A press is `search.open r.id`.
- With nothing typed `search.text` is empty and the results are the person's favourites, recent files and commands. Draw a placeholder with `if typed { ... }` and `else { ... }`.
- `r.symbol` is for `shape.icon`, and `r.icon` for `shape.image`: only apps and windows have one. Results with the same `r.group` are beside each other.
- Left and Right move the selection too while nothing is typed, so the results can be in a row.

### Window switcher

`replaces switcher` needs `switcher.apps` in `data`. It is drawn while `Super` or `Alt` is held after Tab, and namiOS moves `a.selected`. `switcher.windows` has the windows of the selected app: Up and Down go through them. A press is `switcher.open` with the id of an app or a window.

### All Apps

`replaces all-apps` needs `apps.found` in `data`. namiOS opens it, has the keyboard and finds the apps. The component draws `apps.typed` and every app found; the one with `a.selected` has to stand out. A press is `apps.open a.id`, which closes it.

- With nothing typed, `apps.found` has all apps in groups: those used last first, then the person's folders, then by kind. An app can be in two of them.
- The arrow keys go to the next app and the one before it, in the order of the list.

### Calendar

`replaces calendar` needs `calendar.days` in `data`: 42 days, to draw in rows of 7 with `wrap true`. namiOS opens it under the clock and closes it, and goes through the months with Left and Right. `calendar.pick d.id` picks a day, and `calendar.events` has that day's events. `calendar.move 1` is the next month and `calendar.move -1` the one before.

### Island

`replaces island` needs `island.activities` in `data`: what goes on now, the most important first. namiOS's Island and the bar's clock aren't drawn while it runs, so show `time.now` too. It takes no space from the windows, and stands with the bar where `at top` or `at bottom` is said.

- Each has `a.id`, `a.kind`, `a.title`, `a.detail` and `a.symbol`, for `shape.icon`. `a.time`, `a.percent`, `a.running` and `a.picture` are there at times: put each in an `if`.
- `a.brief` is true for one that leaves by itself after a few seconds: a notification, a level, a device that connects.
- A press is `island.press a.id`: it stops a recording and opens the others.
- `timer.start 5`, `timer.add 1`, `timer.pause true` and `timer.stop` are for the timer, and `timer.now` has it while one runs.

```nami
data {
	clock time.now
	live island.activities
	first list.first live 1
}
```

### Level

`replaces level` needs `level.now` in `data`. It is missing until a key changes the volume, the brightness or the keyboard's light, and 1.5 seconds after the last press: put everything in `if now { ... }`, with `motion.enter` and `motion.leave`. `now.symbol` is for `shape.icon`.

### Panels of the bar

namiOS opens the panel with its item, closes it with Escape or a press outside, and reads what it shows only while it is open. Each needs its value in `data`:

| | Needs | Also |
|---|---|---|
| `replaces network` | `wifi.networks` | `wifi.on`, `wifi.turn`, `wifi.join n.id` (leaves the one in use). namiOS asks for the password of a new network. Show `n.joining` and `n.trouble` |
| `replaces sound` | `sound.level` | `sound.set`, `sound.muted`, `sound.mute`, `sound.outputs`, `sound.inputs`, `sound.choose d.id` |
| `replaces battery` | `battery.level` | `battery.status`, `battery.charging`, `battery.modes`, `battery.choose-mode m.id`, `battery.apps` |
| `replaces do-not-disturb` | `notifications.modes` | `notifications.silent`, `notifications.choose-mode m.id` (turns it off if it is on) |

`settings.show "network"` opens that page of Settings.

### Clipboard

`replaces clipboard` needs `clipboard.history` in `data`. namiOS has the keyboard: what is typed is in `clipboard.typed` and the history has only what matches, the arrow keys move `i.selected`, Return copies it and Delete removes it. Draw every item, or as many as fit with `list.first`. A press is `clipboard.pick i.id`; `clipboard.remove i.id` and `clipboard.clear` are for the others.

- The person is asked before the component runs, whatever else it has: it reads what they copied. What a password manager marks as secret is never in the history.
- It can have no function of its own, nothing from `net` and no `link.open`: what was copied stays in it. `check` refuses these.
- `i.picture` is there for a copied image, for `shape.image`.

### Power menu

`replaces power` needs `session.choices` in `data`: `c.id`, `c.name`, `c.symbol` and `c.asks`. A press is `session.choose c.id`. namiOS asks itself before it restarts, shuts down or logs out, in its own panel, so don't draw a question.

### Shortcuts

`replaces shortcuts` needs `shortcuts.all` in `data`. namiOS has the keyboard: typing an action or pressing its keys finds it (`shortcuts.typed`), and Return does the one with `s.selected`. A press is `shortcuts.run s.id`; the shortcuts of apps (`s.group` is In Apps) only work in the app. There are about 100: one box with two texts for each, with `s.combo`, fits in a view. `s.keys` has the keys one by one.

### Emoji

`replaces emoji` needs `emoji.found` in `data`: a page of 64 at most, to draw in rows of 8 with `wrap true`, as the Up and Down keys go by 8. `e.id` is the emoji, for `shape.text`. A press is `emoji.pick e.id`, which types it in the app in front. `emoji.groups` are the groups, empty while something is typed (`emoji.typed`); `emoji.show g.id` goes to one, and `emoji.move 1` to the next page.

### Lock screen

`replaces lock-screen` draws in place of the clock and the notifications, over the blurred wallpaper. namiOS draws the person's picture, the password field and the row with the battery and the keyboard layout, and checks the password. `password` says where the field is: keep that place free.

```
screen {
	at left
	x 96
	replaces lock-screen
	password right
	...
}
```

- Show the time: `time.now` in `data`, with `every "30s"`. Text without a `color` is dark in the light look and light in the dark one, as the wallpaper behind it is.
- From `desktop` it has `appearance.dark`, `battery`, `media`, `network.kind`, `notifications.all` and `sound`. Nothing in it opens an app, a window, a link or a program.
- `notifications.all` has those since the screen was locked, as much of each as the person picked in Settings (Notifications on the lock screen): all of it, only the app, or none.
- namiOS's own is drawn if the component stops.

It doesn't have to look like a panel (Design). With `layout.circle`, `layout.layers`, `x` and `y` a Dock can be a quarter circle in a corner, and a clock a ring in the middle of the screen. Ask what the person wants it to feel like, draw it with `preview`, look at the picture, and change it.

## widget

```
widget {
	size medium
	text "Electricity in {zone}"
	text "{current.price} €/MWh" {
		headline true
	}
	chart "" prices {
		x unix_seconds
		y price
		kind line
	}
}
```

- `size`: `small` is a square, `medium` is twice as wide, `large` is twice as wide and twice as high. `medium` if not said. A component has one.
- It has the elements of `view`, without `text-field`, `choice` and `slider`: a widget takes no keyboard and nothing is dragged in it. Put those in `view`, with `places settings`.
- Nothing scrolls. `check` says what doesn't fit, with the recorded data. Take the first ones with `list.first`: 5 rows with a `detail` fit in `large` under a headline.
- A small one has room for a line, a headline and a line or a button. Make the headline short: a number and its unit.
- A press beside the controls opens the panel if the component has `bar`, else its page in Settings.

## control-center-tile

```
control-center-tile {
	icon "lightbulb"
	switch "Desk Lamp" on
}
view {
	switch "Lamp" on
	slider "Brightness" level {
		min 0
		max 100
	}
}
```

- `size`: `small` is half of Control Center's width, `medium` is all of it, `large` is all of it and twice as high. `small` if not said. The person can change it there, so all three must work: `check` tries each one.
- A small tile is drawn as namiOS's own: a round button with `icon`, the title, and what it says now. It is made from one element: the first `switch`, else a `text` with `headline true`, else the first element. Its `detail` or value is the line under the title. A press on the round button is that element's `change` or `click`.
- A medium or large one has the elements of `view`, without `text-field`. A medium one has room for two rows. Shapes and layouts from `ui` fill the tile to its edge.
- A press beside the controls opens `view` inside Control Center, if the component has one.
- The tile runs only while Control Center is open.
- Look at it with `nami component preview --place control-center-tile --screenshot out.png`.

The person arranges the tiles with Edit Controls, which writes them in user.nami: each on a line in its order, with a size where it isn't the tile's own. `components` stands for every component's tile that isn't named.

```
namios {
	controls {
		wifi
		bluetooth
		sound
		desk-lamp medium
		components
	}
}
```

## share

Text, a link or an image from another app, through the Share sheet (`Super+S`, or Share… in Files):

```nami
share {
	text word
	link word
}
```

- `text`, `link` and `image`, one or more. Each names a text in `state`, such as `word ""`.
- The component is among the apps in the Share sheet when its `share` block takes what is shared. Chosen, its panel opens with the text in that line, in place of what the line had. The component needs a `view`, whatever `places` has.
- `text`: the text, up to 64 KB. `link`: a web address alone; without `link` it goes to `text`. `image`: the path of the image's file, for a function of a package that takes a `file`.

## Your own functions

For the computer's own commands, files, or logic that std doesn't have. A folder `functions/<name>` with a `package.nami` and a program:

```
package networks {
	functions {
		wifi {
			run "./wifi"
			returns list {
				id text
				metered yes-no
			}
			access {
				commands {
					nmcli
				}
			}
		}
		set-metered {
			run "./set-metered"
			takes {
				id text
				on yes-no
			}
			access {
				commands {
					nmcli
				}
			}
		}
	}
}
```

In `component.nami`: `from ./functions import networks`, then `saved networks.wifi` in `data`, and `networks.set-metered n.id value` in a `change`.

- The program is executable (`chmod +x`), usually `#!/bin/sh`. Each value is an argument of its own, in the order of `takes`. A yes-no is `true` or `false`, a time is Unix seconds, a duration is seconds.
- It prints JSON, or a line for each item with a tab between the fields, in the order of `returns`. Nothing between two tabs is a missing `optional` one. If it fails, namiOS shows the last line of what it wrote to stderr. It runs as the person.
- `run [ "./log" "add" ]` gives the program first words of its own.
- `watch "./battery"` in place of `run "./battery"` is a program that keeps running. It prints its answer once at the start and again at each change, one answer to a line. The `data` line has the newest one, and nothing is asked in between. Use a command that waits for changes, such as `upower --monitor` or `pactl subscribe`, and never a loop with `sleep`. It takes no values. A bar item with one runs for as long as it is in the bar, and namiOS shows a change at once, at most 10 a second. The program ends with the component.
- It has these commands: sh, awk, basename, cat, cut, date, dirname, du, env, expr, find, grep, head, ls, mkdir, mv, paste, rm, sed, seq, sleep, sort, stat, tail, tee, touch, tr, uniq, wc, xargs. Others are named in `access { commands { } }`, and the person is asked to allow them. There is no Python unless it is named.
- It has no network. Fetch in the component and give the function the value.
- `$HOME` is a folder of the component's own that is kept. For a folder or file of the person's, `access { files { folder } }` names the input that holds its path. It can read it, not change it.
- After a click calls a function, the `data` lines of that package are read again.

## What the desktop knows

`from desktop import keyboard` has values the desktop keeps and tells the component of as they change, with no program run for them. An action goes in a `click` or a control, never in `at`.

| | |
|---|---|
| `appearance.dark`, `appearance.set-dark on` | yes-no; the dark look, or the light |
| `apps.all`, `apps.open id` | list `{ id, name, icon }` of the installed apps, by name; opens one, or its next window |
| `battery.level`, `battery.charging` | number, percent, missing without a battery; yes-no |
| `bluetooth.available`, `bluetooth.on`, `bluetooth.turn on` | yes-no: whether the computer has it; whether it is on; turns it on or off |
| `bluetooth.devices` | list `{ name, connected }` of the paired devices |
| `brightness.level`, `brightness.set percent` | number, percent, missing when the screen has none; sets it, 1 to 100 |
| `dock.apps` | list `{ id, name, icon, open, windows, focused, pinned }`: the pinned apps, then the others that are open. `windows` is how many are open |
| `dock.open id` | opens the app, or its next window |
| `keyboard.layout`, `keyboard.next-layout` | text: the layout in use, as `DK`, empty when there is only one; the next one |
| `media.now` | `{ title, app, playing, artist optional, art optional }`, missing with nothing to play |
| `media.toggle`, `media.next`, `media.previous` | plays or pauses; the next track; the one before |
| `memory.now`, `processor.now` | number: percent in use |
| `memory.history`, `processor.history` | list of numbers for `shape.line`: the last minute, one for each second |
| `memory.show`, `processor.show` | opens namiOS's own panel |
| `network.kind` | text: `wired`, `wireless`, or empty when offline |
| `notifications.all` | list `{ id, app, title, text, urgent, buttons, time optional, icon optional }`, newest first. `buttons` is a list `{ key, label }`, `icon` is for `image.show` and `shape.image` |
| `notifications.new` | those shown as they arrive, in the same form |
| `notifications.open id`, `notifications.press id key` | what a press on it does; one of its buttons |
| `notifications.dismiss id`, `notifications.clear` | removes one; removes all |
| `notifications.silent`, `notifications.silence on` | yes-no: Do Not Disturb; turns it on or off |
| `search.text`, `search.results` | text; list `{ id, name, about, kind, group, symbol, selected, icon optional }` |
| `search.open id` | opens a result |
| `session.lock`, `session.sleep`, `session.show` | locks the screen; sleeps; opens namiOS's panel to sleep, restart, shut down or log out |
| `sound.level`, `sound.muted` | number, percent, missing without a sound device; yes-no |
| `sound.set percent`, `sound.mute on` | sets the volume, 0 to 100; turns the sound off or on |
| `switcher.apps` | list `{ id, name, icon, windows, minimized, selected }`, last used first |
| `switcher.windows` | list `{ id, title, minimized, selected }`: those of the selected app |
| `switcher.open id` | goes to that app or window |
| `wifi.available`, `wifi.on`, `wifi.turn on` | yes-no: whether the computer has it; whether it is on; turns it on or off |
| `wifi.network`, `wifi.show` | text: the network's name, missing without one; opens namiOS's list of networks |
| `windows.all` | list `{ id, app, title, icon, focused, minimized, workspace optional }`, last used first |
| `windows.previews` | `windows.all` with `picture`, a live picture of the window for `image.show` and `shape.image`, and `ratio`, its width by its height |
| `windows.focus id`, `windows.close id`, `windows.minimize id` | brings a window to the front; closes it; minimizes it |
| `windows.move id workspace` | moves it to the workspace with that id |
| `workspaces.all`, `workspaces.show id` | list `{ id, number, shown, screen }`; goes to one |

`brightness`, `wifi`, `bluetooth` and `apps.all` are read every 5 seconds, and `windows.previews` every second for the window in use and every 5 for the others: only while they are used, the pictures while they are drawn. Draw previews in something that opens: an `if`, a panel, the window switcher.

An `icon`, `picture` or `art` is a picture for `image.show` and `shape.image`. A component that uses only these, with no host, command, file or `link.open`, runs without asking: it has no way to send what it sees. Otherwise the person allows it by turning it on in Settings, or with `nami desktop allow <component>`.

`nami desktop allow --json` lists the components that ask, and for what. You can run `nami desktop allow <component>` if the person's agents.nami has `access` in `allow`. Else it fails with `needs_person`: tell the person what the component reaches and why, and that they can allow it in Settings, at Desktop. Never write that rule yourself.

They count as `watch`: a bar item with one keeps running and can have a `click`. They're for the bar, the Dock, widgets, Search and the island, not for a page in Settings. `check` and `preview` use an example value, or the one in `test/run.json` (`{"keyboard.layout": "US"}`).

## On their desktop, before it is changed

Show a change of the look on the person's own desktop and let them decide there. Don't describe it, and don't write it first:

```sh
nami desktop preview style.nami --ask "A warmer look" --json
nami desktop preview --ask "The Dock on the left" --json --edits '[{"set": {"path": ["namios", "dock", "position"], "value": "left"}}]'
```

- It takes a `style.nami`, a `theme.nami` and a component's folder, one of each, and `--edits` as `nami config json` takes them, for `appearance`, `bar`, `dock`, `widgets`, `windows` and `icons` in `namios`. Nothing is written.
- Run it in the background: it runs until they answer. It follows the files, so when they ask for something else, edit the same file and save. A new set of edits is a new run: stop the one before.
- The first line is `{"shown": ...}`. Then `nami desktop screenshot` lets you look at it yourself.
- They have Before, After, Discard and Apply on the desktop. `{"answer": "apply"}`, exit code 0: the files are linked where they are and turned on, and the edits are in user.nami. Keep the files where they stay, such as `~/.local/share/nami/styles/`, not in a temporary folder. `{"answer": "discard"}`, exit code 1: nothing was changed.
- After edits are applied, `nami apply --user --why "<what they asked for>"` puts them in the history.
- An item in the bar, a widget and a page in Settings can't be shown this way. Use `nami component preview` for a picture.

## Shown once

`nami desktop show form.nami` (or on stdin) opens a view at once and prints what the person answers. Use it to ask something, or to show a result with controls, without installing a component. The file is a component's without `places`; it can import only std and ui, and what it shows goes in `data`. `answer.send value` in a click prints the value and closes the view. Several values go in one text: `answer.send "{where}: {note}"`. A view closed without an answer exits with code 1. A picture is a file beside the view, `image.show "cover.png"`, and the command sends it along. Say who you are with `--app`.

`nami desktop show --live view.nami` keeps the view open and reads new values for its `state` from stdin, a JSON object to a line. Use it for a task that takes a while, or for a view that changes with every answer:

```nami
from desktop import answer

component "Copy" {
	state {
		percent 0
		step "Starting"
		done []
	}
	view {
		progress step percent
		for f in done {
			row f.name f.size
		}
		button "Stop" {
			click {
				answer.send "stop"
			}
		}
	}
}
```

```sh
mkfifo to-view
nami desktop show --live copy.nami < to-view > answers &
exec 3> to-view
echo '{"percent": 40, "step": "Copying", "done": [{"name": "a.iso", "size": "1.2 GB"}]}' >&3
exec 3>&-
```

- Only names in `state` can be given, with the same kind of value as there. A line that is wrong is said on stderr, and the view stays as it is.
- Each `answer.send` prints a line, and the view stays open.
- The end of stdin closes the view, with exit code 0. When the person closes it, the exit code is 1.
- Lines that come faster than 20 a second are joined: the last value of each name counts.

## Test data

In the component's folder `test`:

- `fetch.json`: `{"https://api.example.com/v1/departures": {"departures": []}}`. The key is the start of the address, with what is in `{ }` encoded. The longest that fits is used. Record a real answer, cut to the fields you use.
- `bin/nmcli`: a script in place of a command. Your own programs run for real then, with `$HOME` empty at first, so this is how you test them. A program that needs no named command runs without any of this.
- `run.json`: instead of a run, what a function gives: `{"networks.wifi": [{"id": "a", "metered": true}]}`. JSON, or the text it would print. A key can have arguments: `"networks.wifi home"`. A failure is `{"code": 1, "err": "what it says"}`. One that prints nothing needs `""`.
- `state.json`: the state it is pictured with, `{"open": true}` for one that opens under the pointer. Without it, the values in `state`.
- `now`: the time it is, in UTC, such as `2026-12-27T14:00:00`. Set it to when you recorded the answers. It is a fixed day without it, so that a picture is the same each time.

## Wording

- Short, precise and technical. Sentence case: "Next departures", not "Next Departures".
- A title is a noun: "Provider". A button is a verb: "Test", "Stop".
- Numbers with units: "8 min", "24 °C", "1.2 GB".
- No exclamation marks, emoji, "please" or praise.
- The component's name is above the view already. Don't repeat it as a section's title, and don't explain what the view shows.

## Publishing

`nami component check` on the package's folder also says what a published component can't have:

- a host at `example.com`, or a host or function with no recorded answer (`fetch.json`, `run.json`: the store's picture is made from them, and no program of the component's is run for it)
- a link, a file over 1 MB, or more than 5 MB in all
- a `package.nami` that doesn't install the component under the package's name

Use hosts that need no key and allow this use of their data. Name the source and its licence in a `note` if the licence asks for it. No real names in the recorded data. `nami package publish` then takes the package as it is.
