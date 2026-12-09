# Leonida Menu — plan

Menu en jeu pour le moteur Larp (solo, fichiers de l'utilisateur). **Code 100 % à nous** : aucun code ni nom tiers.

- Cœur de Menyoo DX12 fermé → on ne s'en inspire que pour l'idée (menu, profils, téléports).
- Contrat avec le moteur : DLL dans `Larp\mods\` exportant `victory_mod_init` (table C documentée dans la doc du moteur).
- Étape 1 (faite) : crate sans dépendance, interrupteur + action + log, test de rendu. Non compilé.
- Étape 2 : pages (onglets, couleurs) via les champs v2 de la table, après vérification de leur disposition mémoire.
- Étape 3 : adresses du jeu trouvées par nos propres recherches (table `cheats.txt` du moteur), pas copiées.
- Limite : page = grille ASCII 64x22 ; un overlay graphique 4K est un autre chantier.
