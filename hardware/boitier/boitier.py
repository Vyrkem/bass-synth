"""Boîtier de la pédale, en millimètres. Brouillon : à ajuster quand les PCB existeront.

    uv run --python 3.12 --with build123d python boitier.py

X : gauche à droite. Y : avant (footswitches) vers arrière (jacks). Z : bas en haut.
"""
import sys
from pathlib import Path
from build123d import *

ICI = Path(__file__).parent

# --- Dimensions générales
L, P, H = 176, 150, 74          # largeur, profondeur, hauteur à l'arrière
FOND = 3                        # plaque du dessous
MUR, DESSUS = 3.5, 4
SOUS = H - DESSUS               # dessous de la face supérieure
COUPE = L / 2                   # séparation des deux moitiés
JEU = 0.3
ANGLE = 10                      # pente de toute la face, vers le musicien, en degrés
PLI = P                         # Y où la pente commence (P : toute la face)
DEUX_MOITIES = False            # d'une pièce sur la Saturn 2, debout sur le côté avant ou arrière

# Tout ce qui est fixé à la face (écran, contrôles, renfort) est coté à plat,
# puis incliné par pente().

# --- Écran Waveshare ESP32-P4-WIFI6-Touch-LCD-4.3 (fichier STEP du fabricant)
VITRE = (114.4, 66.8, 1.65)
ECRAN = (L / 2, P - 8 - VITRE[1] / 2)
CORPS_X, CORPS_Y = (-48.98, 54.95), (-30.23, 30.23)   # autour du centre de la vitre
VIS_ECRAN = [(x, y) for x in (-43.76, 48.25) for y in (-25, 25)]
BOUT_ENTRETOISE = 11.15

# --- Contrôles
ENCODEURS = [(L / 2 + d, 64) for d in (-50, -30, -10, 10, 30, 50)]
BOUTONS = [(16.5, y) for y in (136, 119, 102, 85)]
NOMS_BOUTONS = ("RETOUR", "PAGE", "SAUVER", "SPLIT")
POTARDS = [(159.5, 126), (159.5, 96)]
NOMS_POTARDS = ("SENS", "VOLUME")
FOOT = [(28, 26), (88, 26), (148, 26)]
LEDS = [(x, 47) for x, _ in FOOT]

# --- PCB de façade : son dessus est à cette distance sous la face supérieure
PCB_FACADE = 14.9
POTEAUX = [(8, 55), (68, 53), (108, 53), (168, 55), (8, 110.5), (168, 111)]

# --- Nucleo-144 (UM2407, figure 6), couchée, sur entretoises M3 de 10 mm
NUCLEO = (21.3, 70)
TROUS_NUCLEO = [(105.41, 10.87), (104.14, 59.13), (53.34, 43.89), (29.21, 12.14), (29.21, 57.86)]

# --- Pièces d'assemblage
BOSSES = [(7.5, 7.5), (L - 7.5, 7.5), (74, 7.5), (L - 74, 7.5), (7.5, P - 7.5), (L - 7.5, P - 7.5)]
COLONNES = [(58, 29), (118, 29)]
RENFORT = (5, 2.5, L - 5, 43)   # bande d'aluminium de 3 mm sous les footswitches
INSERT_M3, INSERT_M25 = 4.2, 3.6

# --- Panneaux arrière : x min, x max, puis (nom, x, hauteur, diamètre).
# Le dessus du shield est supposé à 27,2 mm. Le DIN (SDS-50J) a son centre 10 mm plus haut.
# Les DIN font 21 mm de haut : ils passent sous l'écran, pas sous les boutons ni les brides.
SHIELD = 27.2
PANNEAUX = {
    "gauche": (9, 83, [("OUT", 25, 34, 11.5), ("9V", 44, 34, 11), ("MIDI IN", 62, SHIELD + 10, 16)]),
    "droit": (93, 167, [("MIDI OUT", 114, SHIELD + 10, 16), ("BASSE", 152, 34, 11.5)]),
}
PANNEAU_Z = (19, 50.3)


def boite(x0, y0, z0, x1, y1, z1):
    return Pos((x0 + x1) / 2, (y0 + y1) / 2, (z0 + z1) / 2) * Box(x1 - x0, y1 - y0, z1 - z0)


def cyl(x, y, z0, z1, d):
    return Pos(x, y, (z0 + z1) / 2) * Cylinder(d / 2, z1 - z0)


def cyl_y(x, z, y0, y1, d):
    return Pos(x, (y0 + y1) / 2, z) * Rot(90, 0, 0) * Cylinder(d / 2, y1 - y0)


def cyl_x(y, z, x0, x1, d):
    return Pos((x0 + x1) / 2, y, z) * Rot(0, 90, 0) * Cylinder(d / 2, x1 - x0)


def pente(p):
    """Incline autour du pli une pièce dessinée à plat."""
    return Pos(0, PLI, H) * Rot(ANGLE, 0, 0) * Pos(0, -PLI, -H) * p


def au_dessus(z):
    """Tout ce qui dépasse de la hauteur z, mesurée à plat, côté footswitches."""
    return pente(boite(-10, -40, z, L + 10, PLI + 40, z + 80))


def bloc_incline(d, z0, y0, y1, dessus):
    b = boite(d, y0, z0, L - d, y1, dessus)
    return b - au_dessus(dessus)


def coque():
    c = plein = bloc_incline(0, FOND, 0, P, H)
    c = fillet(c.edges().filter_by(Axis.Z), 6)
    haut = c.faces().sort_by(Axis.Z)[-1].edges()
    c = fillet(haut, 2)
    plein = c
    c -= bloc_incline(MUR, FOND - 1, MUR, P - MUR, SOUS)

    plus = [cyl(x, y, FOND, 17, 9) for x, y in BOSSES]
    plus += [pente(cyl(x, y, H - PCB_FACADE, SOUS + 1, 7)) for x, y in POTEAUX]
    # appuis de la bande d'aluminium, sur les côtés et devant
    zb = SOUS - 3
    plus += [pente(boite(1, 0, zb - 7, 9, 43, zb)) & plein, pente(boite(L - 9, 0, zb - 7, L - 1, 43, zb)) & plein]
    plus += [pente(boite(1, -10, zb - 7, L - 1, 6.5, zb)) & plein]
    # blocs vissés ensemble de part et d'autre de la coupe
    if DEUX_MOITIES:
        plus += [boite(COUPE - 8, MUR, 20, COUPE + 8, 11, 32), boite(COUPE - 5, 140, FOND, COUPE + 5, P - MUR, 18)]
    for p in plus:
        c += p

    cx, cy = ECRAN
    moins = [pente(boite(cx - VITRE[0] / 2 - JEU, cy - VITRE[1] / 2 - JEU, H - VITRE[2] - 0.15,
                   cx + VITRE[0] / 2 + JEU, cy + VITRE[1] / 2 + JEU, H + 1)),
             pente(boite(cx + CORPS_X[0] - 0.4, cy + CORPS_Y[0] - 0.4, SOUS - 1,
                   cx + CORPS_X[1] + 0.4, cy + CORPS_Y[1] + 0.4, H + 1)),
             # accès à la carte SD, au bord arrière
             pente(boite(81, 145.5, H - 11.5, 101, P + 3, H + 3))]
    moins += [pente(cyl(x, y, SOUS - 1, H + 1, 7.4)) for x, y in ENCODEURS + POTARDS]
    moins += [pente(cyl(x, y, SOUS - 1, H + 1, 12.4)) for x, y in BOUTONS]
    moins += [pente(cyl(x, y, SOUS - 1, H + 3, 12.4)) for x, y in FOOT]
    moins += [pente(cyl(x, y, SOUS - 1, H + 3, 5.2)) for x, y in LEDS]
    moins += [cyl(x, y, FOND - 1, 13, INSERT_M3) for x, y in BOSSES]
    moins += [pente(cyl(x, y, H - PCB_FACADE - 1, SOUS - 2, INSERT_M25)) for x, y in POTEAUX]
    if DEUX_MOITIES:
        moins += [cyl_x(7.5, 26, COUPE - 9, COUPE + 9, 3.4), cyl_x(143, 10, COUPE - 6, COUPE + 6, 3.4)]
    for x0, x1, _ in PANNEAUX.values():
        moins.append(boite(x0 + 5, P - MUR - 1, PANNEAU_Z[0] + 4, x1 - 5, P + 1, PANNEAU_Z[1] - 3.5))
        moins += [cyl_y(x, z, P - MUR - 1, P + 1, 2.8) for x in (x0 + 2.5, x1 - 2.5)
                  for z in (PANNEAU_Z[0] + 2, PANNEAU_Z[1] - 1.9)]
    # aération et écoulement de la résine
    for y in range(62, 128, 9):
        moins += [boite(-1, y, 20, MUR + 1, y + 3, 36), boite(L - MUR - 1, y, 20, L + 1, y + 3, 36)]
    for m in moins:
        c -= m

    textes = [(n, x, y - 8.4, 2.6) for n, (x, y) in zip(NOMS_BOUTONS, BOUTONS)]
    textes += [(n, x, y - 11.5, 3) for n, (x, y) in zip(NOMS_POTARDS, POTARDS)]
    for t, x, y, taille in textes:
        c -= pente(extrude(Pos(x, y, H - 0.5) * Text(t, taille, font="DejaVu Sans"), 1))
    return c


def panneau(nom):
    x0, x1, trous = PANNEAUX[nom]
    y0, y1 = P - MUR - 3, P - MUR
    p = boite(x0 + JEU, y0, PANNEAU_Z[0] + JEU, x1 - JEU, y1, PANNEAU_Z[1] - JEU)
    for x in (x0 + 2.5, x1 - 2.5):
        for z in (PANNEAU_Z[0] + 2, PANNEAU_Z[1] - 1.9):
            p -= cyl_y(x, z, y0 - 1, P + 1, 2.8)
    for t, x, z, d in trous:
        p -= cyl_y(x, z, y0 - 1, P + 1, d)
        plan = Plane(origin=(x, y1, 25.6), x_dir=(-1, 0, 0), z_dir=(0, 1, 0))
        p -= extrude(plan * Text(t, 2.6, font="DejaVu Sans"), -0.5)
    return p


def bride(x):
    """Barre vissée aux entretoises de l'écran : elle tire la vitre contre son appui."""
    cy = ECRAN[1]
    z1 = H - BOUT_ENTRETOISE
    xc = ECRAN[0] + x
    b = boite(xc - 5, cy - 36.5, z1 - 5, xc + 5, cy + 34.4, z1)
    b += boite(xc - 5, cy - 36.5, z1, xc + 5, cy - 31.5, SOUS) + boite(xc - 5, cy + 31.4, z1, xc + 5, cy + 34.4, SOUS)
    for y in (-25, 25):
        b -= cyl(xc, cy + y, z1 - 6, z1 + 1, 2.8)
    return pente(b)


def plaque_fond():
    f = fillet(boite(0, 0, 0, L, P, FOND).edges().filter_by(Axis.Z), 6)
    for x, y in BOSSES + COLONNES:
        f -= cyl(x, y, -1, FOND + 1, 3.4)
    for u, v in TROUS_NUCLEO:
        f -= cyl(NUCLEO[0] + u, NUCLEO[1] + v, -1, FOND + 1, 3.4)
    return f


def renfort(a_plat=False):
    x0, y0, x1, y1 = RENFORT
    r = boite(x0, y0, SOUS - 3, x1, y1, SOUS)
    for x, y in FOOT:
        r -= cyl(x, y, SOUS - 4, SOUS + 1, 12.4)
    return r if a_plat else pente(r)


def colonne(x, y):
    """Le renfort s'appuie dessus ; elle se visse par le fond, dans un insert M3."""
    c = boite(x - 6, y - 6, FOND, x + 6, y + 6, H) - au_dessus(SOUS - 3)
    return c - cyl(x, y, FOND - 1, FOND + 9, INSERT_M3)


def pieces():
    c = coque()
    r = {}
    if DEUX_MOITIES:
        r["coque_gauche"] = c & boite(-1, -1, -1, COUPE, P + 1, H + 1)
        r["coque_droite"] = c & boite(COUPE, -1, -1, L + 1, P + 1, H + 1)
    else:
        r["coque"] = c
    for n in PANNEAUX:
        r[f"panneau_{n}"] = panneau(n)
    r["bride_ecran_gauche"] = bride(VIS_ECRAN[0][0])
    r["bride_ecran_droite"] = bride(VIS_ECRAN[2][0])
    r["colonne_gauche"] = colonne(*COLONNES[0])
    r["colonne_droite"] = colonne(*COLONNES[1])
    r["fond_alu_3mm"] = plaque_fond()
    r["renfort_alu_3mm"] = renfort()
    return r


if __name__ == "__main__":
    sortie = Path(sys.argv[1]) if len(sys.argv) > 1 else ICI
    sortie.mkdir(exist_ok=True)
    tout = pieces()
    for n, p in tout.items():
        if "alu" in n:                          # découpe laser : contour à plat
            plat = renfort(a_plat=True) if "renfort" in n else p
            e = ExportDXF(unit=Unit.MM)
            e.add_shape(Pos(0, 0, -plat.bounding_box().min.Z) * plat.faces().sort_by(Axis.Z)[0])
            e.write(str(sortie / f"{n}.dxf"))
        export_stl(p, str(sortie / f"{n}.stl"), tolerance=0.05, angular_tolerance=0.2)
        b = p.bounding_box().size
        print(f"{n:20s} {b.X:6.1f} x {b.Y:6.1f} x {b.Z:5.1f} mm  solides {len(p.solids())}  valide {p.is_valid}")
    export_step(Compound(children=list(tout.values())), str(sortie / "boitier.step"))
