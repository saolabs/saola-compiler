            let parentElement = this.parentElement;
            let parentReactive = null;
            return this.wrapper((parentElement) => [
            this.html(`e1`, "button", parentElement,
                { events: { click: [(event) => setN(pick(1))] } },
                (parentElement) => [
                this.text('x')
                ]),
            this.text('\n')
            ]);
