"""The painted tiles of cobaltsql.org: one drawing per part of the user guide, in one pigment.

A drawing is SVG in a 100 x 100 box. `l` is a line, `w` a wash of thin pigment, `f` full pigment.
Every tile gets the same corner ornament; where four tiles meet, the corners make a flower.
"""

CORNER = '<path class="w" d="M0 0H17C17 9 9 17 0 17Z"/><path class="l t" d="M0 17C9 17 17 9 17 0M0 9C5 9 9 5 9 0M12 12 19 19"/><circle class="f" cx="20.5" cy="20.5" r="1.9"/>'
CORNERS = "".join(f'<g transform="rotate({r} 50 50)">{CORNER}</g>' for r in (0, 90, 180, 270))

DRAWINGS = {
    # a windmill: getting started
    "start": '<path class="w" d="M41 79 45 47H55L59 79Z"/><path class="l" d="M41 79 45 47 50 41 55 47 59 79ZM27 79H73M47 79V69H53V79"/><g transform="rotate(20 50 45)"><path class="w" d="M51 43V21H59V41ZM52 46H74V54H54ZM49 47V69H41V49ZM48 44H26V36H46Z"/><path class="l" d="M50 45V19M50 45H76M50 45V71M50 45H24"/><path class="l t" d="M51 21H59V41M74 46V54H54M49 69H41V49M26 44V36H46M51 28H59M51 35H59M67 46V54M60 46V54M49 62H41M49 55H41M33 44V36M40 44V36"/></g><circle class="f" cx="50" cy="45" r="2.4"/>',
    # a jar of pigment: installing
    "install": '<path class="w" d="M37 42C27 50 28 68 38 75H62C72 68 73 50 63 42Z"/><path class="l" d="M39 34H61M41 34V41C27 48 26 68 38 76H62C74 68 73 48 59 41V34M36 29H64V34H36Z"/><path class="l t" d="M31 53H69M31 66H69"/><path class="l" d="M50 54V65M45 61 50 66 55 61"/>',
    # two jars on one line: connections
    "connect": '<path class="w" d="M22 47V62C22 67 40 67 40 62V47ZM60 47V62C60 67 78 67 78 62V47Z"/><path class="l" d="M22 43V62C22 67 40 67 40 62V43M60 43V62C60 67 78 67 78 62V43M40 56C46 56 45 48 50 48S54 56 60 56"/><ellipse class="l" cx="31" cy="43" rx="9" ry="3.6"/><ellipse class="l" cx="69" cy="43" rx="9" ry="3.6"/><path class="l t" d="M22 53C22 57 40 57 40 53M60 53C60 57 78 57 78 53"/><path class="l" d="M50 40V32M44 41 40 35M56 41 60 35"/>',
    # a key: signing in
    "key": '<circle class="w" cx="37" cy="42" r="12"/><circle class="l" cx="37" cy="42" r="13"/><circle class="l t" cx="37" cy="42" r="5"/><path class="l" d="M46 51 72 77M63 68 69 62M69 74 75 68"/><path class="l t" d="M31 30 28 25M25 39 19 38M43 30 45 24"/>',
    # a quill on lines: the editor
    "query": '<path class="w" d="M46 58C46 40 58 26 74 23C74 40 66 54 50 59Z"/><path class="l" d="M38 71 46 58C46 40 58 26 74 23C74 40 66 54 50 59L46 58M46 58 65 34"/><path class="l t" d="M54 47 53 40M59 42 68 41M52 51 62 50"/><path class="l" d="M25 77H75M25 68H33M46 68H66"/>',
    # an hourglass: history
    "history": '<path class="w" d="M38 34H62C61 43 54 46 50 50C46 46 39 43 38 34ZM36 73C38 63 46 62 50 60C54 62 62 63 64 73Z"/><path class="l" d="M32 25H68M32 76H68M36 25C36 42 48 43 48 50S36 60 36 76M64 25C64 42 52 43 52 50S64 60 64 76"/><path class="l t" d="M50 50V66M31 29H69M31 72H69"/>',
    # a chequered floor: results
    "grid": '<path class="w" d="M25 30H42V42H25ZM58 30H75V42H58ZM42 42H58V54H42ZM25 54H42V66H25ZM58 54H75V66H58Z"/><path class="l" d="M25 30H75V74H25Z"/><path class="l t" d="M42 30V74M58 30V74M25 42H75M25 54H75M25 66H75"/>',
    # tulips of three heights: charts
    "chart": '<path class="w" d="M26 49C26 41 28 39 31 44C33 39 38 41 38 49C38 56 26 56 26 49ZM44 34C44 26 47 23 50 28C53 23 56 26 56 34C56 41 44 41 44 34ZM62 55C62 47 65 45 68 50C71 45 74 47 74 55C74 62 62 62 62 55Z"/><path class="l" d="M26 40C26 57 38 57 38 40L32 46ZM44 24C44 42 56 42 56 24L50 30ZM62 46C62 63 74 63 74 46L68 52ZM32 53V76M50 38V76M68 59V76M24 76H76"/><path class="l t" d="M32 70C27 69 26 65 26 62M50 66C56 65 58 60 58 55M50 58C45 57 43 53 43 49M68 73C73 72 74 69 74 67"/>',
    # a ship: exports
    "export": '<path class="w" d="M28 62H73L66 73H35ZM51 27C60 34 62 44 60 53H51ZM47 32C40 38 36 45 34 53H47Z"/><path class="l" d="M27 62H74L66 73H35ZM49 62V22M51 27C60 34 62 44 60 54H51ZM47 32C40 38 36 45 34 54H47ZM49 22 60 25 49 28"/><path class="l t" d="M21 79C25 76 28 76 32 79S39 82 43 79S50 76 54 79S61 82 65 79S72 76 78 79M38 67H40M48 67H50M58 67H60"/>',
    # a brush: editing data
    "edit": '<path class="w" d="M29 74C28 64 35 58 42 59C46 65 41 73 29 74Z"/><path class="l" d="M27 76C27 64 34 57 41 58L46 63C47 70 39 76 27 76ZM41 58 70 25C73 22 78 27 75 30L46 63"/><path class="l t" d="M44 54 50 59M32 72 39 65M55 76H74M60 69H74"/>',
    # a branching tree: plans
    "plan": '<path class="w" d="M42 22H58V34H42ZM22 44H38V56H22ZM62 44H78V56H62ZM52 65H66V77H52ZM71 65H80V77H71Z"/><path class="l" d="M42 22H58V34H42ZM22 44H38V56H22ZM62 44H78V56H62ZM52 65H66V77H52ZM71 65H80V77H71ZM50 34V39H30V44M50 39H70V44M70 56V60H59V65M70 60H76V65"/>',
    # a dial: Query Store and dashboards
    "dial": '<path class="w" d="M50 60 70 45A25 25 0 0 1 75 60Z"/><path class="l" d="M25 62A25 25 0 0 1 75 62ZM50 60 66 41"/><path class="l t" d="M31 62A19 19 0 0 1 69 62M30 47 33 49M39 38 41 42M50 35V39M36 72H64M41 78H59"/><circle class="f" cx="50" cy="60" r="3"/>',
    # woven threads: Fabric
    "fabric": '<path class="w" d="M34 25H42V75H34ZM58 25H66V75H58ZM25 46H75V54H25Z"/><path class="l" d="M34 25V33M42 25V33M34 42V58M42 42V58M34 67V75M42 67V75M46 25V46M54 25V46M46 54V75M54 54V75M58 25V33M66 25V33M58 42V58M66 42V58M58 67V75M66 67V75M25 34H75M25 42H75M25 58H75M25 66H75M25 46H34M25 54H34M42 46H58M42 54H58M66 46H75M66 54H75"/>',
    # an open book: notebooks
    "notebook": '<path class="w" d="M50 34C43 28 32 28 23 31V70C32 67 43 67 50 73Z"/><path class="l" d="M50 34C43 28 32 28 23 31V70C32 67 43 67 50 73C57 67 68 67 77 70V31C68 28 57 28 50 34ZM50 34V73"/><path class="l t" d="M29 39C34 38 40 39 44 41M29 47C34 46 40 47 44 49M29 55C34 54 40 55 44 57M56 41C60 39 66 38 71 39M57 62V52M63 60V46M69 59V50"/>',
    # a flame: Spark
    "spark": '<path class="w" d="M50 74C40 74 36 66 40 57C43 60 45 59 46 54C52 57 62 62 58 70C56 73 53 74 50 74Z"/><path class="l" d="M50 77C34 77 28 63 35 50C38 54 41 54 42 50C42 40 46 30 57 22C55 33 60 37 64 43C73 57 68 77 50 77Z"/><path class="l t" d="M50 77C42 76 39 68 43 60C46 63 49 61 49 56C55 60 60 66 57 73"/>',
    # a duck: local files
    "local": '<path class="w" d="M31 54C40 60 50 50 62 52C70 53 76 50 78 47C78 62 68 69 53 69C38 69 29 64 31 54Z"/><path class="l" d="M22 40 29 36C30 28 44 27 45 37C46 44 41 47 44 50C54 54 70 55 79 45C79 62 69 70 53 70C36 70 27 62 32 50C34 45 30 44 29 42Z"/><circle class="f" cx="35.500" cy="36.500" r="1.900"/><path class="l t" d="M47 58C54 64 64 62 69 56M21 77C26 74 30 74 35 77S44 80 49 77S58 74 63 77S72 80 79 77"/>',
    # a crate: dacpac and bacpac
    "package": '<path class="w" d="M26 41 50 52V79L26 67Z"/><path class="l" d="M50 28 74 40V67L50 79 26 67V40ZM26 40 50 52 74 40M50 52V79"/><path class="l t" d="M38 34 62 46V56M32 61 42 66M32 55 42 60"/>',
    # a carrier bird: coding agents
    "agent": '<path class="w" d="M43 50C46 36 56 27 70 24C70 38 65 49 55 55Z"/><path class="l" d="M22 47C26 40 36 40 41 47C45 34 55 26 71 23C71 40 64 51 55 56C62 59 69 61 77 60C67 71 45 70 36 58C33 52 28 49 22 47Z"/><circle class="f" cx="32" cy="46.500" r="1.700"/><path class="l t" d="M48 48 64 32M53 51 67 38M22 49V54M16 54H28V62H16ZM16 54 22 58 28 54"/>',
    # a globe: other databases and maps
    "world": '<path class="w" d="M50 26C38 32 38 68 50 74C62 68 62 32 50 26Z"/><circle class="l" cx="50" cy="50" r="25"/><path class="l t" d="M50 25C36 34 36 66 50 75C64 66 64 34 50 25ZM50 25V75M25 50H75M29 38C40 42 60 42 71 38M29 62C40 58 60 58 71 62"/>',
    # a sun with rays: appearance and settings
    "settings": '<circle class="w" cx="50" cy="50" r="13"/><circle class="l" cx="50" cy="50" r="14"/><path class="l" d="M50 30V22M50 78V70M30 50H22M78 50H70M36 36 30 30M70 70 64 64M36 64 30 70M70 30 64 36"/><path class="l t" d="M42 32 40 26M58 32 60 26M42 68 40 74M58 68 60 74M32 42 26 40M32 58 26 60M68 42 74 40M68 58 74 60M44 48H46M54 48H56M45 55C48 58 52 58 55 55"/>',
    # a lighthouse: help
    "help": '<path class="w" d="M43 45H57L60 75H40ZM57 35 78 28V46Z"/><path class="l" d="M40 75 44 42H56L60 75ZM43 42V32H57V42M41 32 50 24 59 32ZM30 75H70"/><path class="l t" d="M43 52H57M42 62H58M58 35 77 29M58 39 77 45M42 35 27 30M42 39 27 44M50 34V40"/>',
    # a shield: privacy
    "shield": '<path class="w" d="M50 26C57 31 65 33 72 33C73 54 66 69 50 77Z"/><path class="l" d="M50 25C43 31 35 33 28 33C27 54 34 69 50 78C66 69 73 54 72 33C65 33 57 31 50 25Z"/><path class="l" d="M40 51 48 59 61 43"/>',
}


def tile(name, extra=""):
    """The tile as an SVG element, hidden from screen readers: a label always stands beside it."""
    return f'<svg class="tile {extra}" viewBox="0 0 100 100" aria-hidden="true" focusable="false"><g>{CORNERS}{DRAWINGS[name]}</g></svg>'
